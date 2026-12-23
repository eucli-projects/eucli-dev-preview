//! Preset plan resolution, sequential execution with template substitution, rollback, and teardown.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crate::error::{PreviewError, Result};
use crate::launcher::RunningStep;
use crate::manifest::{load_action, EucliRunClient};
use crate::model::{
    ExecutionPlan, Preset, ResolvedStepPlan, RunReceipt, StepReceipt, RUN_READY_PREFIX,
};
use crate::store::write_json_atomic;
use crate::template::interpolate;

#[derive(Debug, Clone, Default)]
pub struct PlanOverrides {
    pub step_dirs: BTreeMap<String, PathBuf>,
    pub step_args: BTreeMap<String, Vec<String>>,
    pub vars: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct ExecuteOptions {
    pub ready_timeout: Duration,
    pub json: bool,
    pub ready_file: Option<PathBuf>,
    pub stop_on_stdin_eof: bool,
}

/// Resolves every step in `preset` into concrete working directories, commands, env, and args.
pub fn resolve_plan(
    preset: &Preset,
    client: &EucliRunClient,
    overrides: &PlanOverrides,
) -> Result<ExecutionPlan> {
    preset.validate()?;

    let known_steps: std::collections::BTreeSet<&str> =
        preset.steps.iter().map(|s| s.id.as_str()).collect();
    for step_id in overrides.step_dirs.keys() {
        if !known_steps.contains(step_id.as_str()) {
            return Err(PreviewError::InvalidArg(format!(
                "--step-dir references unknown step `{step_id}` in preset `{}`",
                preset.name
            )));
        }
    }
    for step_id in overrides.step_args.keys() {
        if !known_steps.contains(step_id.as_str()) {
            return Err(PreviewError::InvalidArg(format!(
                "--step-arg references unknown step `{step_id}` in preset `{}`",
                preset.name
            )));
        }
    }

    let mut steps = Vec::with_capacity(preset.steps.len());
    for step in &preset.steps {
        let (command, cwd, mut env) = if let Some(raw_cmd) = &step.command {
            let cwd = if let Some(override_dir) = overrides.step_dirs.get(&step.id) {
                ensure_dir(override_dir)?
            } else if let Some(declared_cwd) = &step.cwd {
                ensure_dir(declared_cwd)?
            } else {
                std::env::current_dir().map_err(|source| PreviewError::Io {
                    context: format!("resolve cwd for step `{}`", step.id),
                    source,
                })?
            };
            (raw_cmd.clone(), cwd, BTreeMap::new())
        } else {
            let repo_id = step.repo.as_deref().unwrap_or("");
            let action_name = step.action.as_deref().unwrap_or("");
            let repo_dir = if let Some(override_dir) = overrides.step_dirs.get(&step.id) {
                ensure_dir(override_dir)?
            } else {
                client.resolve_repo_path(repo_id)?
            };
            let action_spec = load_action(&repo_dir, action_name)?;
            (action_spec.command, action_spec.cwd, action_spec.env)
        };

        for (k, v) in &step.env {
            env.insert(k.clone(), v.clone());
        }

        let mut args = step.args.clone();
        if let Some(extra) = overrides.step_args.get(&step.id) {
            args.extend(extra.iter().cloned());
        }

        steps.push(ResolvedStepPlan {
            id: step.id.clone(),
            command,
            cwd,
            args,
            env,
            ready: step.ready.clone(),
        });
    }

    Ok(ExecutionPlan {
        preset: preset.name.clone(),
        description: preset.description.clone(),
        steps,
    })
}

/// Runs a resolved `ExecutionPlan` with dynamic template interpolation, rollback on failure,
/// lifecycle supervision, and reverse-order clean teardown.
pub fn execute_plan(
    plan: &ExecutionPlan,
    vars: &BTreeMap<String, String>,
    options: &ExecuteOptions,
) -> Result<RunReceipt> {
    let mut started: Vec<RunningStep> = Vec::with_capacity(plan.steps.len());
    let mut outputs_by_step: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();

    for step in &plan.steps {
        let resolved_args = match interpolate_args(&step.args, &outputs_by_step, vars) {
            Ok(a) => a,
            Err(err) => {
                teardown_reverse(&mut started);
                return Err(err);
            }
        };
        let resolved_env = match interpolate_env(&step.env, &outputs_by_step, vars) {
            Ok(e) => e,
            Err(err) => {
                teardown_reverse(&mut started);
                return Err(err);
            }
        };

        eprintln!(
            "[eucli-dev-preview] starting step `{}` (cwd={})...",
            step.id,
            step.cwd.display()
        );

        match RunningStep::spawn_and_wait(
            &step.id,
            &step.command,
            &step.cwd,
            &resolved_env,
            &resolved_args,
            &step.ready,
            options.ready_timeout,
        ) {
            Ok(running) => {
                eprintln!(
                    "[eucli-dev-preview] step `{}` ready (pid={})",
                    running.id, running.pid
                );
                outputs_by_step.insert(running.id.clone(), running.outputs.clone());
                started.push(running);
            }
            Err(err) => {
                eprintln!(
                    "[eucli-dev-preview] step `{}` failed, rolling back {} started step(s)...",
                    step.id,
                    started.len()
                );
                teardown_reverse(&mut started);
                return Err(err);
            }
        }
    }

    let receipt = RunReceipt {
        preset: plan.preset.clone(),
        steps: started
            .iter()
            .map(|s| StepReceipt {
                id: s.id.clone(),
                pid: s.pid,
                outputs: s.outputs.clone(),
            })
            .collect(),
    };

    if let Some(path) = &options.ready_file {
        if let Err(err) = write_json_atomic(path, &receipt) {
            teardown_reverse(&mut started);
            return Err(err);
        }
    }

    if options.json {
        let compact = serde_json::to_string(&receipt).expect("serialize run receipt");
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{RUN_READY_PREFIX}{compact}");
        let _ = out.flush();
    } else {
        eprintln!(
            "[eucli-dev-preview] preset `{}` ready ({} step(s)). Press Ctrl+C or close the primary window to stop.",
            receipt.preset,
            receipt.steps.len()
        );
    }

    wait_until_shutdown(&mut started, options.stop_on_stdin_eof);
    eprintln!("[eucli-dev-preview] shutting down steps in reverse order...");
    teardown_reverse(&mut started);
    eprintln!("[eucli-dev-preview] all steps stopped cleanly.");

    Ok(receipt)
}

fn interpolate_args(
    args: &[String],
    outputs: &BTreeMap<String, BTreeMap<String, String>>,
    vars: &BTreeMap<String, String>,
) -> Result<Vec<String>> {
    let mut out = Vec::with_capacity(args.len());
    for arg in args {
        out.push(interpolate(arg, outputs, vars)?);
    }
    Ok(out)
}

fn interpolate_env(
    env: &BTreeMap<String, String>,
    outputs: &BTreeMap<String, BTreeMap<String, String>>,
    vars: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for (k, v) in env {
        out.insert(k.clone(), interpolate(v, outputs, vars)?);
    }
    Ok(out)
}

fn wait_until_shutdown(started: &mut [RunningStep], stop_on_stdin_eof: bool) {
    let stop_flag = Arc::new(AtomicBool::new(false));
    let signal_flag = Arc::clone(&stop_flag);
    let _ = ctrlc::set_handler(move || {
        signal_flag.store(true, Ordering::SeqCst);
    });

    if stop_on_stdin_eof {
        let stdin_flag = Arc::clone(&stop_flag);
        thread::spawn(move || {
            let stdin = std::io::stdin();
            let mut reader = BufReader::new(stdin.lock());
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) => {
                        stdin_flag.store(true, Ordering::SeqCst);
                        break;
                    }
                    Ok(_) => {
                        if line.trim().eq_ignore_ascii_case("stop") {
                            stdin_flag.store(true, Ordering::SeqCst);
                            break;
                        }
                    }
                    Err(_) => {
                        stdin_flag.store(true, Ordering::SeqCst);
                        break;
                    }
                }
            }
        });
    }

    while !stop_flag.load(Ordering::SeqCst) {
        if let Some(primary) = started.last_mut() {
            if let Some(status) = primary.try_wait() {
                eprintln!(
                    "[eucli-dev-preview] primary step `{}` exited (code: {:?})",
                    primary.id,
                    status.code()
                );
                break;
            }
        }
        let mut upstream_exited = false;
        let dep_count = started.len().saturating_sub(1);
        for dep in started.iter_mut().take(dep_count) {
            if let Some(status) = dep.try_wait() {
                eprintln!(
                    "[eucli-dev-preview] upstream step `{}` exited unexpectedly (code: {:?})",
                    dep.id,
                    status.code()
                );
                upstream_exited = true;
                break;
            }
        }
        if upstream_exited {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn teardown_reverse(started: &mut Vec<RunningStep>) {
    while let Some(mut step) = started.pop() {
        eprintln!("[eucli-dev-preview] stopping step `{}`...", step.id);
        step.stop();
    }
}

fn ensure_dir(path: &Path) -> Result<PathBuf> {
    if !path.is_dir() {
        return Err(PreviewError::RepoNotFound(path.display().to_string()));
    }
    std::fs::canonicalize(path)
        .map(strip_verbatim_prefix)
        .or_else(|_| Ok(path.to_path_buf()))
}

#[cfg(windows)]
fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        PathBuf::from(stripped)
    } else {
        path
    }
}

#[cfg(not(windows))]
fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    path
}
