//! End-to-end integration tests for `eucli-dev-preview` built-in preset store & runner.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};
use tempfile::TempDir;

const RUN_READY_PREFIX: &str = "EUCLI-DEV-PREVIEW-RUN-READY: ";

fn bin_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_eucli-dev-preview"))
}

/// Writes a plain, zero-protocol fake repo whose action just emits bare JSON on stdout.
fn write_plain_repo(
    root: &Path,
    action_name: &str,
    step_label: &str,
    json_payload: &Value,
    events_file: &Path,
    crash_on_start: bool,
) {
    fs::create_dir_all(root).expect("create fake repo dir");
    let script_path = root.join("launch.mjs");
    let manifest_path = root.join("eucli-run.json");

    let script = format!(
        r#"import fs from 'node:fs'
import process from 'node:process'

const LABEL = {label}
const PAYLOAD = {payload}
const EVENTS_FILE = {events_file}
const CRASH = {crash}

const argv = process.argv.slice(2)
fs.appendFileSync(EVENTS_FILE, JSON.stringify({{ event: 'start', label: LABEL, argv, cwd: process.cwd(), extraEnv: process.env.TEST_EXTRA || '' }}) + '\n')

if (CRASH) {{
  process.stderr.write('simulated step crash\n')
  process.exit(17)
}}

// Emit plain bare JSON (zero external protocol prefix!)
process.stdout.write(JSON.stringify(PAYLOAD) + '\n')

process.stdin.resume()
process.stdin.on('data', (chunk) => {{
  if (String(chunk).trim() === 'stop') shutdown()
}})
process.stdin.on('end', () => shutdown())

let done = false
function shutdown() {{
  if (done) return
  done = true
  fs.appendFileSync(EVENTS_FILE, JSON.stringify({{ event: 'stop', label: LABEL }}) + '\n')
  process.exit(0)
}}
"#,
        label = serde_json::to_string(step_label).unwrap(),
        payload = serde_json::to_string(json_payload).unwrap(),
        events_file = serde_json::to_string(&events_file.to_string_lossy()).unwrap(),
        crash = crash_on_start,
    );

    fs::write(&script_path, script).expect("write launch.mjs");
    let manifest = json!({
        "actions": {
            action_name: "node launch.mjs"
        }
    });
    fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .expect("write eucli-run.json");
}

fn read_events(events_file: &Path) -> Vec<Value> {
    let text = fs::read_to_string(events_file).unwrap_or_default();
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("parse event"))
        .collect()
}

#[test]
fn preset_crud_and_validation_in_isolated_store() {
    let tmp = TempDir::new().expect("temp dir");
    let store = tmp.path().join("presets.json");

    let valid_preset = json!({
        "name": "pair-demo",
        "description": "two step pair",
        "steps": [
            {
                "id": "svc",
                "command": "node svc.mjs",
                "ready": { "mode": "json-line", "requiredFields": ["url", "token"] }
            },
            {
                "id": "ui",
                "command": "node ui.mjs",
                "args": ["--url", "{{svc.url}}", "--token", "{{svc.token}}"],
                "ready": { "mode": "json-line", "requiredFields": ["cdpUrl"] }
            }
        ]
    });

    // Register succeeds
    let reg = Command::new(bin_path())
        .args([
            "--store",
            store.to_str().unwrap(),
            "preset",
            "register",
            "--json",
            &valid_preset.to_string(),
        ])
        .output()
        .expect("register");
    assert!(
        reg.status.success(),
        "{}",
        String::from_utf8_lossy(&reg.stderr)
    );

    // Duplicate without --force fails
    let dup = Command::new(bin_path())
        .args([
            "--store",
            store.to_str().unwrap(),
            "preset",
            "register",
            "--json",
            &valid_preset.to_string(),
        ])
        .output()
        .expect("dup register");
    assert!(!dup.status.success());

    // Overwrite with --force succeeds
    let force_reg = Command::new(bin_path())
        .args([
            "--store",
            store.to_str().unwrap(),
            "preset",
            "register",
            "--force",
            "--json",
            &valid_preset.to_string(),
        ])
        .output()
        .expect("force register");
    assert!(force_reg.status.success());

    // List & show work
    let list_out = Command::new(bin_path())
        .args([
            "--store",
            store.to_str().unwrap(),
            "preset",
            "list",
            "--json",
        ])
        .output()
        .expect("list");
    assert!(list_out.status.success());
    let listed: Value = serde_json::from_slice(&list_out.stdout).unwrap();
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["name"], "pair-demo");

    let show_out = Command::new(bin_path())
        .args([
            "--store",
            store.to_str().unwrap(),
            "preset",
            "show",
            "pair-demo",
            "--json",
        ])
        .output()
        .expect("show");
    assert!(show_out.status.success());
    let shown: Value = serde_json::from_slice(&show_out.stdout).unwrap();
    assert_eq!(shown["steps"].as_array().unwrap().len(), 2);

    // Invalid forward reference rejected at register time
    let bad_preset = json!({
        "name": "bad-ref",
        "steps": [
            { "id": "first", "command": "node a.mjs", "args": ["{{second.url}}"] },
            { "id": "second", "command": "node b.mjs" }
        ]
    });
    let bad = Command::new(bin_path())
        .args([
            "--store",
            store.to_str().unwrap(),
            "preset",
            "register",
            "--json",
            &bad_preset.to_string(),
        ])
        .output()
        .expect("bad register");
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("not an earlier step"));

    // Remove works
    let rm = Command::new(bin_path())
        .args([
            "--store",
            store.to_str().unwrap(),
            "preset",
            "remove",
            "pair-demo",
        ])
        .output()
        .expect("remove");
    assert!(rm.status.success());

    let list_after = Command::new(bin_path())
        .args([
            "--store",
            store.to_str().unwrap(),
            "preset",
            "list",
            "--json",
        ])
        .output()
        .expect("list after");
    let listed_after: Value = serde_json::from_slice(&list_after.stdout).unwrap();
    assert_eq!(listed_after.as_array().unwrap().len(), 0);
}

#[test]
fn run_two_step_preset_interpolates_outputs_vars_overrides_and_stops_in_reverse() {
    let tmp = TempDir::new().expect("temp dir");
    let store = tmp.path().join("presets.json");
    let events = tmp.path().join("events.jsonl");
    let ready_file = tmp.path().join("ready.json");
    let svc_dir = tmp.path().join("repo-svc");
    let ui_dir = tmp.path().join("repo-ui");
    let ui_branch_dir = tmp.path().join("repo-ui-branch");

    write_plain_repo(
        &svc_dir,
        "dev-preview",
        "svc",
        &json!({ "url": "http://127.0.0.1:42100", "accessKey": "abc/123+xyz=" }),
        &events,
        false,
    );
    write_plain_repo(
        &ui_dir,
        "dev-preview",
        "ui-main",
        &json!({ "cdpUrl": "http://127.0.0.1:42200" }),
        &events,
        false,
    );
    write_plain_repo(
        &ui_branch_dir,
        "dev-preview",
        "ui-branch",
        &json!({ "cdpUrl": "http://127.0.0.1:42201" }),
        &events,
        false,
    );

    let preset = json!({
        "name": "svc-ui",
        "steps": [
            {
                "id": "svc",
                "repo": "fake-svc",
                "action": "dev-preview",
                "args": ["--preset", "showcase"],
                "ready": { "mode": "json-line", "requiredFields": ["url", "accessKey"] }
            },
            {
                "id": "ui",
                "repo": "fake-ui",
                "action": "dev-preview",
                "args": ["--box-url", "{{svc.url}}", "--box-key", "{{svc.accessKey}}", "--tag", "{{var.tag}}"],
                "env": { "TEST_EXTRA": "from-{{svc.url}}" },
                "ready": { "mode": "json-line", "requiredFields": ["cdpUrl"] }
            }
        ]
    });

    let reg = Command::new(bin_path())
        .args([
            "--store",
            store.to_str().unwrap(),
            "preset",
            "register",
            "--json",
            &preset.to_string(),
        ])
        .output()
        .expect("register");
    assert!(reg.status.success());

    // Run overriding step dirs (simulating arbitrary branch worktree) + step arg + runtime var
    let mut child = Command::new(bin_path())
        .args([
            "--store",
            store.to_str().unwrap(),
            "run",
            "svc-ui",
            "--step-dir",
            &format!("svc={}", svc_dir.display()),
            "--step-dir",
            &format!("ui={}", ui_branch_dir.display()),
            "--step-arg",
            "ui=--headless",
            "--var",
            "tag=pilot",
            "--json",
            "--ready-file",
            ready_file.to_str().unwrap(),
            "--stop-on-stdin-eof",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn run");

    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    reader.read_line(&mut line).expect("read run ready");
    let payload = line
        .trim()
        .strip_prefix(RUN_READY_PREFIX)
        .expect("run ready prefix");
    let receipt: Value = serde_json::from_str(payload).expect("parse run receipt");
    assert_eq!(receipt["preset"], "svc-ui");
    assert_eq!(receipt["steps"].as_array().unwrap().len(), 2);
    assert_eq!(receipt["steps"][0]["outputs"]["accessKey"], "abc/123+xyz=");
    assert_eq!(
        receipt["steps"][1]["outputs"]["cdpUrl"],
        "http://127.0.0.1:42201"
    );

    let file_json: Value = serde_json::from_str(&fs::read_to_string(&ready_file).unwrap()).unwrap();
    assert_eq!(file_json, receipt);

    let mut stdin = child.stdin.take().unwrap();
    let _ = stdin.write_all(b"stop\n");
    drop(stdin);
    assert!(child.wait().unwrap().success());

    let evs = read_events(&events);
    assert_eq!(evs.len(), 4);
    assert_eq!(evs[0]["event"], "start");
    assert_eq!(evs[0]["label"], "svc");

    assert_eq!(evs[1]["event"], "start");
    assert_eq!(evs[1]["label"], "ui-branch");
    assert_eq!(
        evs[1]["argv"],
        json!([
            "--box-url",
            "http://127.0.0.1:42100",
            "--box-key",
            "abc/123+xyz=",
            "--tag",
            "pilot",
            "--headless"
        ])
    );
    assert_eq!(evs[1]["extraEnv"], "from-http://127.0.0.1:42100");

    // Reverse teardown: ui-branch stops BEFORE svc
    assert_eq!(evs[2]["event"], "stop");
    assert_eq!(evs[2]["label"], "ui-branch");
    assert_eq!(evs[3]["event"], "stop");
    assert_eq!(evs[3]["label"], "svc");
}

#[test]
fn missing_required_field_or_downstream_crash_rolls_back_upstream() {
    let tmp = TempDir::new().expect("temp dir");
    let store = tmp.path().join("presets.json");
    let events = tmp.path().join("events.jsonl");
    let svc_dir = tmp.path().join("svc");
    let crash_dir = tmp.path().join("crash-ui");

    write_plain_repo(
        &svc_dir,
        "dev-preview",
        "svc",
        &json!({ "url": "http://127.0.0.1:43100" }),
        &events,
        false,
    );
    write_plain_repo(
        &crash_dir,
        "dev-preview",
        "crash-ui",
        &json!({}),
        &events,
        true,
    );

    // Case 1: missing required field on step 1 fails fast
    let missing_field_preset = json!({
        "name": "missing-field",
        "steps": [
            {
                "id": "svc",
                "repo": "s",
                "action": "dev-preview",
                "ready": { "mode": "json-line", "requiredFields": ["url", "missingKey"] }
            }
        ]
    });
    assert!(Command::new(bin_path())
        .args([
            "--store",
            store.to_str().unwrap(),
            "preset",
            "register",
            "--json",
            &missing_field_preset.to_string(),
        ])
        .status()
        .unwrap()
        .success());

    let out1 = Command::new(bin_path())
        .args([
            "--store",
            store.to_str().unwrap(),
            "run",
            "missing-field",
            "--step-dir",
            &format!("svc={}", svc_dir.display()),
            "--stop-on-stdin-eof",
        ])
        .stdin(Stdio::piped())
        .output()
        .expect("run missing-field");
    assert!(!out1.status.success());
    assert!(String::from_utf8_lossy(&out1.stderr).contains("missingKey"));

    // Case 2: step 2 crashes -> step 1 is cleanly rolled back
    fs::write(&events, "").unwrap();
    let crash_preset = json!({
        "name": "crash-rollback",
        "steps": [
            {
                "id": "svc",
                "repo": "s",
                "action": "dev-preview",
                "ready": { "mode": "json-line", "requiredFields": ["url"] }
            },
            {
                "id": "ui",
                "repo": "u",
                "action": "dev-preview",
                "args": ["--url", "{{svc.url}}"],
                "ready": { "mode": "json-line", "requiredFields": ["cdpUrl"] }
            }
        ]
    });
    assert!(Command::new(bin_path())
        .args([
            "--store",
            store.to_str().unwrap(),
            "preset",
            "register",
            "--json",
            &crash_preset.to_string(),
        ])
        .status()
        .unwrap()
        .success());

    let out2 = Command::new(bin_path())
        .args([
            "--store",
            store.to_str().unwrap(),
            "run",
            "crash-rollback",
            "--step-dir",
            &format!("svc={}", svc_dir.display()),
            "--step-dir",
            &format!("ui={}", crash_dir.display()),
            "--stop-on-stdin-eof",
        ])
        .stdin(Stdio::piped())
        .output()
        .expect("run crash-rollback");
    assert!(!out2.status.success());

    let evs = read_events(&events);
    assert_eq!(evs.len(), 3);
    assert_eq!(evs[0]["event"], "start");
    assert_eq!(evs[0]["label"], "svc");
    assert_eq!(evs[1]["event"], "start");
    assert_eq!(evs[1]["label"], "crash-ui");
    assert_eq!(evs[2]["event"], "stop");
    assert_eq!(evs[2]["label"], "svc");
}
