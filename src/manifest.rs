//! Reading declared actions from any repository's `eucli-run.json` and resolving IDs via `eucli-run`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use crate::error::{PreviewError, Result};

const CANDIDATE_MANIFESTS: &[&str] = &["eucli-run.json", ".eucli-run/actions.json"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionSpec {
    pub repo_dir: PathBuf,
    pub command: String,
    pub cwd: PathBuf,
    pub env: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default)]
pub struct EucliRunClient {
    pub bin: Option<PathBuf>,
    pub registry: Option<PathBuf>,
}

impl EucliRunClient {
    fn base_command(&self) -> Command {
        let exe = self
            .bin
            .as_deref()
            .unwrap_or_else(|| Path::new("eucli-run"));
        let mut cmd = Command::new(exe);
        if let Some(reg) = &self.registry {
            cmd.arg("--registry").arg(reg);
        }
        cmd
    }

    pub fn resolve_repo_path(&self, repo_id: &str) -> Result<PathBuf> {
        let output = self
            .base_command()
            .arg("path")
            .arg(repo_id)
            .output()
            .map_err(|source| PreviewError::Io {
                context: format!("invoke eucli-run path {repo_id}"),
                source,
            })?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
            let message = if !stderr.is_empty() { stderr } else { stdout };
            return Err(PreviewError::EucliRunFailed {
                query: format!("path {repo_id}"),
                message,
            });
        }
        let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if raw.is_empty() {
            return Err(PreviewError::EucliRunFailed {
                query: format!("path {repo_id}"),
                message: "eucli-run returned an empty path".to_string(),
            });
        }
        let path = PathBuf::from(raw);
        if !path.is_dir() {
            return Err(PreviewError::RepoNotFound(path.display().to_string()));
        }
        Ok(path)
    }
}

/// Loads a named action directly from `repo_dir`'s `eucli-run.json` (works on any branch/worktree).
pub fn load_action(repo_dir: &Path, action_name: &str) -> Result<ActionSpec> {
    if !repo_dir.is_dir() {
        return Err(PreviewError::RepoNotFound(repo_dir.display().to_string()));
    }
    let manifest_path = CANDIDATE_MANIFESTS
        .iter()
        .map(|rel| repo_dir.join(rel))
        .find(|p| p.is_file())
        .ok_or_else(|| PreviewError::ManifestNotFound(repo_dir.to_path_buf()))?;

    let content = std::fs::read_to_string(&manifest_path).map_err(|source| PreviewError::Io {
        context: format!("read {}", manifest_path.display()),
        source,
    })?;
    let root: Value =
        serde_json::from_str(&content).map_err(|e| PreviewError::InvalidManifest {
            path: manifest_path.clone(),
            message: format!("invalid JSON: {e}"),
        })?;
    let obj = root
        .as_object()
        .ok_or_else(|| PreviewError::InvalidManifest {
            path: manifest_path.clone(),
            message: "top-level value must be a JSON object".to_string(),
        })?;

    let manifest_dir = manifest_path.parent().unwrap_or(repo_dir);
    let default_cwd = match obj.get("cwd") {
        None | Some(Value::Null) => manifest_dir.to_path_buf(),
        Some(Value::String(s)) => resolve_against(manifest_dir, Path::new(s)),
        Some(_) => {
            return Err(PreviewError::InvalidManifest {
                path: manifest_path,
                message: "`cwd` must be a string".to_string(),
            })
        }
    };

    let raw_action = obj
        .get("actions")
        .and_then(Value::as_object)
        .and_then(|actions| actions.get(action_name))
        .ok_or_else(|| PreviewError::MissingAction {
            repo: repo_dir.to_path_buf(),
            action: action_name.to_string(),
        })?;

    match raw_action {
        Value::String(command) => Ok(ActionSpec {
            repo_dir: repo_dir.to_path_buf(),
            command: command.clone(),
            cwd: default_cwd,
            env: BTreeMap::new(),
        }),
        Value::Object(map) => {
            let command = map
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if command.is_empty() {
                return Err(PreviewError::InvalidManifest {
                    path: manifest_path,
                    message: format!("action `{action_name}` requires a non-empty `command`"),
                });
            }
            let cwd = match map.get("cwd") {
                None | Some(Value::Null) => default_cwd,
                Some(Value::String(s)) => resolve_against(manifest_dir, Path::new(s)),
                Some(_) => {
                    return Err(PreviewError::InvalidManifest {
                        path: manifest_path,
                        message: format!("action `{action_name}` `cwd` must be a string"),
                    })
                }
            };
            let mut env = BTreeMap::new();
            if let Some(raw_env) = map.get("env").and_then(Value::as_object) {
                for (k, v) in raw_env {
                    let Some(val) = v.as_str() else {
                        return Err(PreviewError::InvalidManifest {
                            path: manifest_path,
                            message: format!("action `{action_name}` env `{k}` must be a string"),
                        });
                    };
                    env.insert(k.clone(), val.to_string());
                }
            }
            Ok(ActionSpec {
                repo_dir: repo_dir.to_path_buf(),
                command,
                cwd,
                env,
            })
        }
        _ => Err(PreviewError::InvalidManifest {
            path: manifest_path,
            message: format!("action `{action_name}` must be a string or object"),
        }),
    }
}

fn resolve_against(base: &Path, candidate: &Path) -> PathBuf {
    if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        base.join(candidate)
    }
}
