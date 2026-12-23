//! Portable preset registry stored next to the CLI executable (or at `--store`).

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::{PreviewError, Result};
use crate::model::{Preset, PresetStoreFile, STORE_SCHEMA_VERSION};

const DEFAULT_STORE_FILENAME: &str = "presets.json";

#[derive(Debug, Clone)]
pub struct PresetStore {
    path: PathBuf,
}

impl PresetStore {
    pub fn resolve(explicit: Option<PathBuf>) -> Result<Self> {
        let path = match explicit {
            Some(p) => p,
            None => {
                let exe = std::env::current_exe().map_err(|source| PreviewError::Io {
                    context: "resolve current executable path".to_string(),
                    source,
                })?;
                let dir = exe.parent().unwrap_or_else(|| Path::new("."));
                dir.join(DEFAULT_STORE_FILENAME)
            }
        };
        Ok(Self { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<PresetStoreFile> {
        if !self.path.exists() {
            return Ok(PresetStoreFile::default());
        }
        let raw = std::fs::read_to_string(&self.path).map_err(|source| PreviewError::Io {
            context: format!("read preset store {}", self.path.display()),
            source,
        })?;
        let parsed: PresetStoreFile =
            serde_json::from_str(&raw).map_err(|e| PreviewError::InvalidStore {
                path: self.path.clone(),
                message: format!("invalid JSON: {e}"),
            })?;
        if parsed.schema_version != STORE_SCHEMA_VERSION {
            return Err(PreviewError::InvalidStore {
                path: self.path.clone(),
                message: format!(
                    "unsupported schemaVersion {} (expected {STORE_SCHEMA_VERSION})",
                    parsed.schema_version
                ),
            });
        }
        Ok(parsed)
    }

    pub fn save(&self, file: &PresetStoreFile) -> Result<()> {
        write_json_atomic(&self.path, file)
    }

    pub fn register(&self, preset: Preset, force: bool) -> Result<Preset> {
        preset.validate()?;
        let mut store = self.load()?;
        if !force && store.presets.contains_key(&preset.name) {
            return Err(PreviewError::PresetAlreadyExists(preset.name));
        }
        store.presets.insert(preset.name.clone(), preset.clone());
        self.save(&store)?;
        Ok(preset)
    }

    pub fn list(&self) -> Result<Vec<Preset>> {
        let store = self.load()?;
        Ok(store.presets.into_values().collect())
    }

    pub fn get(&self, name: &str) -> Result<Preset> {
        let store = self.load()?;
        store
            .presets
            .get(name)
            .cloned()
            .ok_or_else(|| PreviewError::PresetNotFound(name.to_string()))
    }

    pub fn remove(&self, name: &str) -> Result<Preset> {
        let mut store = self.load()?;
        let removed = store
            .presets
            .remove(name)
            .ok_or_else(|| PreviewError::PresetNotFound(name.to_string()))?;
        self.save(&store)?;
        Ok(removed)
    }
}

/// Atomically writes pretty JSON to `target` via same-directory temp file + rename.
pub fn write_json_atomic<T: Serialize>(target: &Path, value: &T) -> Result<()> {
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|source| PreviewError::Io {
                context: format!("create directory for {}", target.display()),
                source,
            })?;
        }
    }
    let serialized = serde_json::to_string_pretty(value).map_err(|source| PreviewError::Json {
        context: format!("serialize JSON for {}", target.display()),
        source,
    })?;
    let file_name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "store.json".to_string());
    let temp_path = target.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()));
    std::fs::write(&temp_path, format!("{serialized}\n")).map_err(|source| PreviewError::Io {
        context: format!("write temp file {}", temp_path.display()),
        source,
    })?;
    if target.exists() {
        let _ = std::fs::remove_file(target);
    }
    std::fs::rename(&temp_path, target).map_err(|source| PreviewError::Io {
        context: format!("replace {}", target.display()),
        source,
    })?;
    Ok(())
}
