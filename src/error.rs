//! Structured error types for `eucli-dev-preview`.

use std::path::PathBuf;

use thiserror::Error;

pub type Result<T> = std::result::Result<T, PreviewError>;

#[derive(Debug, Error)]
pub enum PreviewError {
    #[error("invalid argument: {0}")]
    InvalidArg(String),

    #[error("preset not found: `{0}`")]
    PresetNotFound(String),

    #[error("preset `{0}` already exists (pass `--force` to overwrite)")]
    PresetAlreadyExists(String),

    #[error("invalid preset `{name}`: {message}")]
    InvalidPreset { name: String, message: String },

    #[error("invalid preset store `{path}`: {message}")]
    InvalidStore { path: PathBuf, message: String },

    #[error("template error: {0}")]
    TemplateError(String),

    #[error("repository directory not found: {0}")]
    RepoNotFound(String),

    #[error("eucli-run failed while resolving `{query}`: {message}")]
    EucliRunFailed { query: String, message: String },

    #[error("action manifest not found in repository: {0}")]
    ManifestNotFound(PathBuf),

    #[error("invalid action manifest `{path}`: {message}")]
    InvalidManifest { path: PathBuf, message: String },

    #[error("repository `{repo}` does not declare action `{action}`")]
    MissingAction { repo: PathBuf, action: String },

    #[error("step `{step_id}` failed: {message}")]
    StepFailed { step_id: String, message: String },

    #[error("step `{step_id}` timed out after {timeout_secs}s waiting to become ready")]
    ReadyTimeout { step_id: String, timeout_secs: u64 },

    #[error("step `{step_id}` ready JSON is missing required non-empty field `{field}`")]
    MissingReadyField { step_id: String, field: String },

    #[error("I/O error during {context}: {source}")]
    Io {
        context: String,
        #[source]
        source: std::io::Error,
    },

    #[error("JSON error during {context}: {source}")]
    Json {
        context: String,
        #[source]
        source: serde_json::Error,
    },
}
