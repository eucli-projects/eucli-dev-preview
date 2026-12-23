//! Library entrypoint for `eucli-dev-preview`.

pub mod cli;
pub mod error;
pub mod launcher;
pub mod manifest;
pub mod model;
pub mod runner;
pub mod store;
pub mod template;

use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

use crate::cli::{
    parse_kv_map, parse_kv_multimap, Cli, Commands, OverrideArgs, PresetSubcommand,
    RegisterPresetArgs,
};
use crate::error::{PreviewError, Result};
use crate::manifest::EucliRunClient;
use crate::model::Preset;
use crate::runner::{execute_plan, resolve_plan, ExecuteOptions, PlanOverrides};
use crate::store::PresetStore;

pub fn run(cli: Cli) -> Result<()> {
    let store = PresetStore::resolve(cli.store)?;
    let client = EucliRunClient {
        bin: cli.eucli_run_bin,
        registry: cli.eucli_run_registry,
    };

    match cli.command {
        Commands::Preset(cmd) => match cmd.action {
            PresetSubcommand::Register(args) => {
                let raw = read_preset_input(&args)?;
                let preset: Preset = serde_json::from_str(&raw).map_err(|source| {
                    PreviewError::Json {
                        context: "parse preset JSON".to_string(),
                        source,
                    }
                })?;
                let saved = store.register(preset, args.force)?;
                println!(
                    "Registered preset `{}` ({} step(s)) in {}",
                    saved.name,
                    saved.steps.len(),
                    store.path().display()
                );
                Ok(())
            }
            PresetSubcommand::List(args) => {
                let presets = store.list()?;
                if args.json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&presets).expect("serialize preset list")
                    );
                } else if presets.is_empty() {
                    println!("No presets registered in {}.", store.path().display());
                } else {
                    for p in presets {
                        let step_ids: Vec<&str> = p.steps.iter().map(|s| s.id.as_str()).collect();
                        let desc = p.description.as_deref().unwrap_or("");
                        if desc.is_empty() {
                            println!("{}  [{}]", p.name, step_ids.join(" -> "));
                        } else {
                            println!("{}  [{}]  {}", p.name, step_ids.join(" -> "), desc);
                        }
                    }
                }
                Ok(())
            }
            PresetSubcommand::Show(args) => {
                let preset = store.get(&args.name)?;
                if args.json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&preset).expect("serialize preset")
                    );
                } else {
                    println!("Name: {}", preset.name);
                    if let Some(desc) = &preset.description {
                        println!("Description: {desc}");
                    }
                    println!("Steps ({}):", preset.steps.len());
                    for (idx, step) in preset.steps.iter().enumerate() {
                        let target = if let Some(cmd) = &step.command {
                            format!("command={cmd}")
                        } else {
                            format!(
                                "repo={} action={}",
                                step.repo.as_deref().unwrap_or(""),
                                step.action.as_deref().unwrap_or("")
                            )
                        };
                        println!("  {}. {} ({})", idx + 1, step.id, target);
                    }
                }
                Ok(())
            }
            PresetSubcommand::Remove(args) => {
                let removed = store.remove(&args.name)?;
                println!(
                    "Removed preset `{}` from {}",
                    removed.name,
                    store.path().display()
                );
                Ok(())
            }
        },
        Commands::Plan(args) => {
            let preset = store.get(&args.name)?;
            let overrides = build_overrides(&args.overrides)?;
            let plan = resolve_plan(&preset, &client, &overrides)?;
            if args.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&plan).expect("serialize execution plan")
                );
            } else {
                println!("Preset: {}", plan.preset);
                for (idx, step) in plan.steps.iter().enumerate() {
                    println!(
                        "  {}. {}  cwd={}  cmd={}  args={:?}",
                        idx + 1,
                        step.id,
                        step.cwd.display(),
                        step.command,
                        step.args
                    );
                }
            }
            Ok(())
        }
        Commands::Run(args) => {
            let preset = store.get(&args.name)?;
            let overrides = build_overrides(&args.overrides)?;
            let plan = resolve_plan(&preset, &client, &overrides)?;
            let exec_opts = ExecuteOptions {
                ready_timeout: Duration::from_secs(args.ready_timeout_secs.max(1)),
                json: args.json,
                ready_file: args.ready_file,
                stop_on_stdin_eof: args.stop_on_stdin_eof,
            };
            let _ = execute_plan(&plan, &overrides.vars, &exec_opts)?;
            Ok(())
        }
    }
}

fn read_preset_input(args: &RegisterPresetArgs) -> Result<String> {
    if let Some(path) = &args.file {
        return std::fs::read_to_string(path).map_err(|source| PreviewError::Io {
            context: format!("read preset file {}", path.display()),
            source,
        });
    }
    if let Some(raw) = &args.json {
        return Ok(raw.clone());
    }
    if args.stdin {
        let mut buf = String::new();
        std::io::stdin()
            .read_to_string(&mut buf)
            .map_err(|source| PreviewError::Io {
                context: "read preset JSON from stdin".to_string(),
                source,
            })?;
        return Ok(buf);
    }
    Err(PreviewError::InvalidArg(
        "register requires one of `--file <PATH>`, `--json <JSON>`, or `--stdin`".to_string(),
    ))
}

fn build_overrides(args: &OverrideArgs) -> Result<PlanOverrides> {
    let raw_dirs = parse_kv_map(&args.step_dirs, "--step-dir")?;
    let step_dirs: BTreeMap<String, PathBuf> = raw_dirs
        .into_iter()
        .map(|(k, v)| (k, PathBuf::from(v)))
        .collect();
    let step_args = parse_kv_multimap(&args.step_args, "--step-arg")?;
    let vars = parse_kv_map(&args.vars, "--var")?;
    Ok(PlanOverrides {
        step_dirs,
        step_args,
        vars,
    })
}
