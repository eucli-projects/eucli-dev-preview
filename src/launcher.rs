//! Cross-platform step process execution, JSON ready capture, and graceful teardown.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use serde_json::Value;

use crate::error::{PreviewError, Result};
use crate::model::{ReadyMode, ReadySpec};
use crate::template::flatten_json_object;

const GRACEFUL_STOP_TIMEOUT: Duration = Duration::from_secs(15);

#[cfg(windows)]
fn quote_extra_arg(arg: &str) -> String {
    let escaped = arg.replace('%', "%%").replace('"', "\\\"");
    if escaped.is_empty()
        || escaped.chars().any(|c| {
            c.is_whitespace()
                || matches!(
                    c,
                    '&' | '|' | '<' | '>' | '^' | '=' | ';' | ',' | '(' | ')' | '"'
                )
        })
    {
        format!("\"{escaped}\"")
    } else {
        escaped
    }
}

#[cfg(not(windows))]
fn quote_extra_arg(arg: &str) -> String {
    if arg.is_empty() {
        return "''".to_string();
    }
    if arg.chars().all(|c| {
        c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | ':' | '=' | '+' | '@')
    }) {
        return arg.to_string();
    }
    format!("'{}'", arg.replace('\'', "'\\''"))
}

fn build_shell_command(
    base_command: &str,
    extra_args: &[String],
    cwd: &Path,
    env: &BTreeMap<String, String>,
) -> Command {
    let mut full = base_command.trim().to_string();
    for arg in extra_args {
        full.push(' ');
        full.push_str(&quote_extra_arg(arg));
    }

    #[cfg(windows)]
    let mut cmd = {
        let mut c = Command::new("cmd.exe");
        c.args(["/d", "/s", "/c"]);
        c.raw_arg(format!("\"{full}\""));
        c
    };

    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new("sh");
        c.args(["-c", &full]);
        c
    };

    cmd.current_dir(cwd);
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd
}

enum ReadySignal {
    Ready(BTreeMap<String, String>),
    Error(PreviewError),
    Eof,
}

/// Handle to one running preset step supervised by `eucli-dev-preview`.
pub struct RunningStep {
    pub id: String,
    pub pid: u32,
    pub outputs: BTreeMap<String, String>,
    child: Child,
    stdin: Option<ChildStdin>,
    stdout_thread: Option<JoinHandle<()>>,
    stderr_thread: Option<JoinHandle<()>>,
    stopped: bool,
}

impl RunningStep {
    pub fn spawn_and_wait(
        step_id: &str,
        command: &str,
        cwd: &Path,
        env: &BTreeMap<String, String>,
        args: &[String],
        ready: &ReadySpec,
        ready_timeout: Duration,
    ) -> Result<Self> {
        let mut child = build_shell_command(command, args, cwd, env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|source| PreviewError::Io {
                context: format!("spawn step `{step_id}`"),
                source,
            })?;

        let pid = child.id();
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let id_for_stderr = step_id.to_string();
        let stderr_thread = thread::spawn(move || {
            if let Some(err) = stderr {
                let reader = BufReader::new(err);
                for line in reader.lines().map_while(std::result::Result::ok) {
                    let mut out = std::io::stderr().lock();
                    let _ = writeln!(out, "[{id_for_stderr}] {line}");
                }
            }
        });

        if ready.mode == ReadyMode::Immediate {
            let id_for_stdout = step_id.to_string();
            let stdout_thread = thread::spawn(move || {
                if let Some(out_pipe) = stdout {
                    let reader = BufReader::new(out_pipe);
                    for line in reader.lines().map_while(std::result::Result::ok) {
                        let mut out = std::io::stderr().lock();
                        let _ = writeln!(out, "[{id_for_stdout}] {line}");
                    }
                }
            });
            return Ok(Self {
                id: step_id.to_string(),
                pid,
                outputs: BTreeMap::new(),
                child,
                stdin,
                stdout_thread: Some(stdout_thread),
                stderr_thread: Some(stderr_thread),
                stopped: false,
            });
        }

        let (tx, rx): (mpsc::Sender<ReadySignal>, Receiver<ReadySignal>) = mpsc::channel();
        let id_for_stdout = step_id.to_string();
        let ready_spec = ready.clone();
        let stdout_thread = thread::spawn(move || {
            if let Some(out_pipe) = stdout {
                let reader = BufReader::new(out_pipe);
                let mut sent_ready = false;
                for line in reader.lines().map_while(std::result::Result::ok) {
                    if !sent_ready {
                        match try_parse_ready_json(&id_for_stdout, &line, &ready_spec) {
                            Ok(Some(outputs)) => {
                                sent_ready = true;
                                let _ = tx.send(ReadySignal::Ready(outputs));
                                continue;
                            }
                            Ok(None) => {}
                            Err(err) => {
                                sent_ready = true;
                                let _ = tx.send(ReadySignal::Error(err));
                                continue;
                            }
                        }
                    }
                    let mut out = std::io::stderr().lock();
                    let _ = writeln!(out, "[{id_for_stdout}] {line}");
                }
            }
            let _ = tx.send(ReadySignal::Eof);
        });

        let deadline = Instant::now() + ready_timeout;
        let outputs = loop {
            let now = Instant::now();
            if now >= deadline {
                let mut temp =
                    Self::unready(step_id, pid, child, stdin, stdout_thread, stderr_thread);
                temp.stop();
                return Err(PreviewError::ReadyTimeout {
                    step_id: step_id.to_string(),
                    timeout_secs: ready_timeout.as_secs(),
                });
            }
            let slice = (deadline - now).min(Duration::from_millis(150));
            match rx.recv_timeout(slice) {
                Ok(ReadySignal::Ready(outputs)) => break outputs,
                Ok(ReadySignal::Error(err)) => {
                    let mut temp =
                        Self::unready(step_id, pid, child, stdin, stdout_thread, stderr_thread);
                    temp.stop();
                    return Err(err);
                }
                Ok(ReadySignal::Eof) => {
                    let status = child.wait().ok();
                    let _ = stdout_thread.join();
                    let _ = stderr_thread.join();
                    return Err(PreviewError::StepFailed {
                        step_id: step_id.to_string(),
                        message: format!(
                            "process exited before emitting ready JSON (exit code: {:?})",
                            status.and_then(|s| s.code())
                        ),
                    });
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if let Ok(Some(status)) = child.try_wait() {
                        let _ = stdout_thread.join();
                        let _ = stderr_thread.join();
                        return Err(PreviewError::StepFailed {
                            step_id: step_id.to_string(),
                            message: format!(
                                "process exited early before emitting ready JSON (exit code: {:?})",
                                status.code()
                            ),
                        });
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let mut temp =
                        Self::unready(step_id, pid, child, stdin, stdout_thread, stderr_thread);
                    temp.stop();
                    return Err(PreviewError::StepFailed {
                        step_id: step_id.to_string(),
                        message: "stdout reader closed unexpectedly before ready JSON".to_string(),
                    });
                }
            }
        };

        Ok(Self {
            id: step_id.to_string(),
            pid,
            outputs,
            child,
            stdin,
            stdout_thread: Some(stdout_thread),
            stderr_thread: Some(stderr_thread),
            stopped: false,
        })
    }

    fn unready(
        step_id: &str,
        pid: u32,
        child: Child,
        stdin: Option<ChildStdin>,
        stdout_thread: JoinHandle<()>,
        stderr_thread: JoinHandle<()>,
    ) -> Self {
        Self {
            id: step_id.to_string(),
            pid,
            outputs: BTreeMap::new(),
            child,
            stdin,
            stdout_thread: Some(stdout_thread),
            stderr_thread: Some(stderr_thread),
            stopped: false,
        }
    }

    pub fn try_wait(&mut self) -> Option<ExitStatus> {
        self.child.try_wait().ok().flatten()
    }

    pub fn stop(&mut self) {
        if self.stopped {
            return;
        }
        self.stopped = true;

        if let Some(mut stdin) = self.stdin.take() {
            let _ = stdin.write_all(b"stop\n");
            let _ = stdin.flush();
            drop(stdin);
        }

        let deadline = Instant::now() + GRACEFUL_STOP_TIMEOUT;
        let mut exited = false;
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                exited = true;
                break;
            }
            thread::sleep(Duration::from_millis(80));
        }

        if !exited {
            force_kill_tree(self.child.id());
            let _ = self.child.kill();
            let _ = self.child.wait();
        }

        if let Some(handle) = self.stdout_thread.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.stderr_thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for RunningStep {
    fn drop(&mut self) {
        self.stop();
    }
}

fn try_parse_ready_json(
    step_id: &str,
    line: &str,
    spec: &ReadySpec,
) -> Result<Option<BTreeMap<String, String>>> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }

    let candidate = if let Some(prefix) = spec.prefix.as_deref().filter(|p| !p.is_empty()) {
        match trimmed.strip_prefix(prefix) {
            Some(rest) => rest.trim(),
            None => return Ok(None),
        }
    } else {
        if !(trimmed.starts_with('{') && trimmed.ends_with('}')) {
            return Ok(None);
        }
        trimmed
    };

    let parsed: Value = match serde_json::from_str::<Value>(candidate) {
        Ok(val) if val.is_object() => val,
        Ok(_) => {
            return Err(PreviewError::StepFailed {
                step_id: step_id.to_string(),
                message: format!("ready JSON line must be an object, got: {candidate}"),
            });
        }
        Err(err) => {
            if spec.prefix.as_deref().is_some_and(|p| !p.is_empty()) {
                return Err(PreviewError::StepFailed {
                    step_id: step_id.to_string(),
                    message: format!("invalid JSON after ready prefix: {err}"),
                });
            }
            return Ok(None);
        }
    };

    let flat = flatten_json_object(&parsed);
    for req in &spec.required_fields {
        let present = flat.get(req).map(|v| !v.trim().is_empty()).unwrap_or(false);
        if !present {
            return Err(PreviewError::MissingReadyField {
                step_id: step_id.to_string(),
                field: req.clone(),
            });
        }
    }

    Ok(Some(flat))
}

#[cfg(windows)]
fn force_kill_tree(pid: u32) {
    let _ = Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(not(windows))]
fn force_kill_tree(_pid: u32) {}
