//! Data models and static validation for CLI-owned presets and execution receipts.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::{PreviewError, Result};
use crate::template::extract_placeholders;

pub const STORE_SCHEMA_VERSION: u32 = 1;
pub const RUN_READY_PREFIX: &str = "EUCLI-DEV-PREVIEW-RUN-READY: ";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetStoreFile {
    pub schema_version: u32,
    #[serde(default)]
    pub presets: BTreeMap<String, Preset>,
}

impl Default for PresetStoreFile {
    fn default() -> Self {
        Self {
            schema_version: STORE_SCHEMA_VERSION,
            presets: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub steps: Vec<StepSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepSpec {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<PathBuf>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub ready: ReadySpec,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadySpec {
    #[serde(default)]
    pub mode: ReadyMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    #[serde(default)]
    pub required_fields: Vec<String>,
}

impl Default for ReadySpec {
    fn default() -> Self {
        Self {
            mode: ReadyMode::JsonLine,
            prefix: None,
            required_fields: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ReadyMode {
    #[default]
    JsonLine,
    Immediate,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedStepPlan {
    pub id: String,
    pub command: String,
    pub cwd: PathBuf,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub ready: ReadySpec,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionPlan {
    pub preset: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub steps: Vec<ResolvedStepPlan>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepReceipt {
    pub id: String,
    pub pid: u32,
    #[serde(default)]
    pub outputs: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunReceipt {
    pub preset: String,
    pub steps: Vec<StepReceipt>,
}

impl Preset {
    /// Validates preset name, step definitions, unique step IDs, and strictly-backward references.
    pub fn validate(&self) -> Result<()> {
        let name = self.name.trim();
        if name.is_empty() || !is_safe_identifier(name) {
            return Err(PreviewError::InvalidPreset {
                name: self.name.clone(),
                message: "preset `name` must start with an ASCII letter/digit and contain only letters, digits, `_`, `-`, `.`".to_string(),
            });
        }
        if self.steps.is_empty() {
            return Err(PreviewError::InvalidPreset {
                name: name.to_string(),
                message: "preset must declare at least one step".to_string(),
            });
        }

        let mut seen_ids = BTreeSet::new();
        for step in &self.steps {
            let id = step.id.trim();
            if id.is_empty() || !is_safe_identifier(id) || id == "var" {
                return Err(PreviewError::InvalidPreset {
                    name: name.to_string(),
                    message: format!(
                        "step `id` `{}` is invalid (must be a safe identifier and cannot be `var`)",
                        step.id
                    ),
                });
            }
            if seen_ids.contains(id) {
                return Err(PreviewError::InvalidPreset {
                    name: name.to_string(),
                    message: format!("duplicate step `id`: `{id}`"),
                });
            }

            let has_repo = step.repo.as_deref().is_some_and(|s| !s.trim().is_empty());
            let has_action = step.action.as_deref().is_some_and(|s| !s.trim().is_empty());
            let has_command = step
                .command
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty());
            match (has_repo, has_action, has_command) {
                (true, true, false) | (false, false, true) => {}
                _ => {
                    return Err(PreviewError::InvalidPreset {
                        name: name.to_string(),
                        message: format!(
                            "step `{id}` must specify either (`repo` + `action`) or `command`, not both or neither"
                        ),
                    });
                }
            }

            // Validate every `{{ref.field}}` in args and env references either `var.*` or an earlier step.
            for arg in &step.args {
                validate_template_refs(name, id, arg, &seen_ids)?;
            }
            for val in step.env.values() {
                validate_template_refs(name, id, val, &seen_ids)?;
            }

            seen_ids.insert(id.to_string());
        }

        Ok(())
    }
}

fn validate_template_refs(
    preset_name: &str,
    step_id: &str,
    template: &str,
    earlier_steps: &BTreeSet<String>,
) -> Result<()> {
    let refs = extract_placeholders(template).map_err(|e| PreviewError::InvalidPreset {
        name: preset_name.to_string(),
        message: format!("step `{step_id}`: {e}"),
    })?;
    for (ns, _field) in refs {
        if ns == "var" {
            continue;
        }
        if !earlier_steps.contains(&ns) {
            return Err(PreviewError::InvalidPreset {
                name: preset_name.to_string(),
                message: format!(
                    "step `{step_id}` references `{{{{{ns}.*}}}}`, but `{ns}` is not an earlier step"
                ),
            });
        }
    }
    Ok(())
}

fn is_safe_identifier(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphanumeric() {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_step(id: &str, args: Vec<&str>) -> StepSpec {
        StepSpec {
            id: id.to_string(),
            repo: Some(format!("repo-{id}")),
            action: Some("dev-preview".to_string()),
            command: None,
            cwd: None,
            args: args.into_iter().map(ToString::to_string).collect(),
            env: BTreeMap::new(),
            ready: ReadySpec::default(),
        }
    }

    #[test]
    fn valid_two_step_preset_passes_validation() {
        let preset = Preset {
            name: "demo-pair".to_string(),
            description: Some("two step".to_string()),
            steps: vec![
                sample_step("svc", vec![]),
                sample_step("app", vec!["--url", "{{svc.url}}", "--tag", "{{var.tag}}"]),
            ],
        };
        assert!(preset.validate().is_ok());
    }

    #[test]
    fn rejects_forward_self_and_unknown_references() {
        let forward = Preset {
            name: "bad-forward".to_string(),
            description: None,
            steps: vec![
                sample_step("first", vec!["{{second.url}}"]),
                sample_step("second", vec![]),
            ],
        };
        assert!(forward.validate().is_err());

        let self_ref = Preset {
            name: "bad-self".to_string(),
            description: None,
            steps: vec![sample_step("only", vec!["{{only.url}}"])],
        };
        assert!(self_ref.validate().is_err());
    }
}
