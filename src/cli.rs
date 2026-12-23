//! Command-line interface for `eucli-dev-preview`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

use crate::error::{PreviewError, Result};

#[derive(Debug, Parser)]
#[command(
    name = "eucli-dev-preview",
    version,
    about = "Zero-invasion preset-based multi-app development preview orchestrator"
)]
pub struct Cli {
    /// Explicit path to the preset store file (default: `presets.json` next to executable)
    #[arg(long, global = true)]
    pub store: Option<PathBuf>,

    /// Explicit path to `eucli-run` executable
    #[arg(long, global = true)]
    pub eucli_run_bin: Option<PathBuf>,

    /// Explicit `eucli-run` registry file path
    #[arg(long, global = true)]
    pub eucli_run_registry: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Manage presets stored inside `eucli-dev-preview`
    Preset(PresetCommand),
    /// Resolve and display the execution plan for a registered preset without launching anything
    Plan(PlanArgs),
    /// Run a registered preset end-to-end
    Run(RunArgs),
}

#[derive(Debug, Args)]
pub struct PresetCommand {
    #[command(subcommand)]
    pub action: PresetSubcommand,
}

#[derive(Debug, Subcommand)]
pub enum PresetSubcommand {
    /// Register or update a named preset in the CLI's own store
    Register(RegisterPresetArgs),
    /// List all registered presets
    List(ListPresetArgs),
    /// Show the full definition of one registered preset
    Show(ShowPresetArgs),
    /// Remove a registered preset from the store
    Remove(RemovePresetArgs),
}

#[derive(Debug, Args)]
pub struct RegisterPresetArgs {
    /// Read preset JSON from a file path
    #[arg(long, conflicts_with_all = ["json", "stdin"])]
    pub file: Option<PathBuf>,

    /// Provide preset JSON directly as a string
    #[arg(long, conflicts_with_all = ["file", "stdin"])]
    pub json: Option<String>,

    /// Read preset JSON from stdin
    #[arg(long, conflicts_with_all = ["file", "json"])]
    pub stdin: bool,

    /// Overwrite an existing preset with the same name
    #[arg(long)]
    pub force: bool,
}

#[derive(Debug, Args)]
pub struct ListPresetArgs {
    /// Output preset list as JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct ShowPresetArgs {
    /// Name of the registered preset
    pub name: String,

    /// Output preset definition as JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct RemovePresetArgs {
    /// Name of the registered preset to remove
    pub name: String,
}

#[derive(Debug, Args)]
pub struct OverrideArgs {
    /// Override a step's repository/working directory (`STEP_ID=PATH`, repeatable)
    #[arg(long = "step-dir", value_name = "STEP_ID=PATH")]
    pub step_dirs: Vec<String>,

    /// Append an extra CLI argument to a step (`STEP_ID=ARG`, repeatable)
    #[arg(long = "step-arg", value_name = "STEP_ID=ARG")]
    pub step_args: Vec<String>,

    /// Provide a runtime template variable (`KEY=VALUE`, referenced as `{{var.KEY}}`)
    #[arg(long = "var", value_name = "KEY=VALUE")]
    pub vars: Vec<String>,
}

#[derive(Debug, Args)]
pub struct PlanArgs {
    /// Name of the registered preset
    pub name: String,

    #[command(flatten)]
    pub overrides: OverrideArgs,

    /// Output resolved plan as JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct RunArgs {
    /// Name of the registered preset
    pub name: String,

    #[command(flatten)]
    pub overrides: OverrideArgs,

    /// Per-step readiness timeout in seconds
    #[arg(long, default_value_t = 180)]
    pub ready_timeout_secs: u64,

    /// Emit a single-line JSON run receipt on stdout once all steps are ready
    #[arg(long)]
    pub json: bool,

    /// Atomically write the JSON run receipt to a file
    #[arg(long)]
    pub ready_file: Option<PathBuf>,

    /// Stop all running steps cleanly when stdin reaches EOF (or receives `stop`)
    #[arg(long)]
    pub stop_on_stdin_eof: bool,
}

pub fn parse_kv_map(raw: &[String], flag_name: &str) -> Result<BTreeMap<String, String>> {
    let mut map = BTreeMap::new();
    for item in raw {
        let (k, v) = split_kv(item, flag_name)?;
        map.insert(k, v);
    }
    Ok(map)
}

pub fn parse_kv_multimap(raw: &[String], flag_name: &str) -> Result<BTreeMap<String, Vec<String>>> {
    let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for item in raw {
        let (k, v) = split_kv(item, flag_name)?;
        map.entry(k).or_default().push(v);
    }
    Ok(map)
}

fn split_kv(item: &str, flag_name: &str) -> Result<(String, String)> {
    let Some((k, v)) = item.split_once('=') else {
        return Err(PreviewError::InvalidArg(format!(
            "{flag_name} expects `KEY=VALUE`, got `{item}`"
        )));
    };
    let key = k.trim();
    if key.is_empty() || v.is_empty() {
        return Err(PreviewError::InvalidArg(format!(
            "{flag_name} key and value must be non-empty, got `{item}`"
        )));
    }
    Ok((key.to_string(), v.to_string()))
}
