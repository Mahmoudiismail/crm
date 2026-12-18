use anyhow::Result;
use clap::Parser;
use crm_tool::manifest::{AppArg, AppManifest, ArgType};
use crm_tool::utils::{intercept_manifest, InterceptResult};
use crm_tool::utils::{load_or_create_config, parse_log_level, setup_logging_with_levels};
use std::path::PathBuf;
use tracing::info;

use crm_updater_app::crm_updater::config::{ReplacementMapEntry, UpdaterConfig};

#[derive(Parser, Debug)]
#[command(author, version, about, long_about = None)]
struct Args {
    #[arg(long, help = "Only run the update pipeline")]
    update_only: bool,

    #[arg(
        long,
        help = "Create a verified diagnostic ZIP in collected_logs and remove archived source files"
    )]
    logs_only: bool,

    #[arg(long, value_name = "PATH", help = "Path to updater configuration JSON")]
    config: Option<PathBuf>,

    #[arg(long, help = "Print the manifest and exit")]
    manifest: bool,
}

fn resolve_config_path(config_arg: Option<&std::path::Path>, exe_dir: &std::path::Path) -> PathBuf {
    match config_arg {
        Some(path) if path.is_absolute() => path.to_path_buf(),
        Some(path) => exe_dir.join(path),
        None => exe_dir.join("updater_config.json"),
    }
}

fn main() -> Result<()> {
    if crm_tool::utils::print_build_info_if_requested("crm_updater") {
        return Ok(());
    }
    let args = Args::parse();

    if args.manifest {
        let manifest = AppManifest {
            plugin_api_version: Some(crm_tool::manifest::PROCESS_PLUGIN_API_VERSION),
            name: "CRM Updater".to_string(),
            description: "Updates the CRM tool and runner, and collects logs locally".to_string(),
            arguments: vec![
                AppArg::new("--config", ArgType::String),
                AppArg::new("--update-only", ArgType::Boolean),
                AppArg::new("--logs-only", ArgType::Boolean),
            ],
        };

        if let InterceptResult::ExitSuccessfully = intercept_manifest(manifest) {
            return Ok(());
        }
    }

    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));

    crm_updater_app::crm_updater::install_builtin_scripts()?;

    let config_path = resolve_config_path(args.config.as_deref(), &exe_dir);

    let default_config = UpdaterConfig {
        downloads_dir: "downloads".to_string(),
        runner_logs_dir: "logs".to_string(),
        log_recipient_email: "admin@example.com".to_string(),
        file_replacement_map: vec![
            ReplacementMapEntry {
                source_file: "crm_updater.exe".to_string(),
                target_path: ".".to_string(),
                executable_name: "crm_updater.exe".to_string(),
                restart_args: None,
                autostart: true,
            },
            ReplacementMapEntry {
                source_file: "runner.exe".to_string(),
                target_path: ".".to_string(),
                executable_name: "runner.exe".to_string(),
                restart_args: None,
                autostart: true,
            },
        ],
        log_stdout_level: "DEBUG".to_string(),
        log_file_level: "TRACE".to_string(),
    };

    if !config_path.exists() {
        load_or_create_config(&config_path, &default_config)?;
        println!(
            "Created default configuration file at {:?}. Please edit it and re-run.",
            config_path
        );
        return Ok(());
    }

    let config: UpdaterConfig = load_or_create_config(&config_path, &default_config)?;

    let _guard = setup_logging_with_levels(
        "crm_updater",
        parse_log_level(&config.log_stdout_level)?,
        parse_log_level(&config.log_file_level)?,
    )?;

    info!("Loaded config: {:#?}", config);

    let run_all = !args.update_only && !args.logs_only;

    if run_all || args.logs_only {
        if let Err(e) = crm_updater_app::crm_updater::logs::process_and_collect_logs(&config) {
            tracing::error!("Logs pipeline failed: {}", e);
            return Err(e);
        }
    }

    if run_all || args.update_only {
        if let Err(e) = crm_updater_app::crm_updater::update::process_update_pipeline(&config) {
            tracing::error!("Update pipeline failed: {}", e);
            return Err(e);
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_path_supports_default_relative_and_absolute_paths() {
        let exe_dir = std::path::Path::new("C:/CRM");
        assert_eq!(
            resolve_config_path(None, exe_dir),
            exe_dir.join("updater_config.json")
        );
        assert_eq!(
            resolve_config_path(Some(std::path::Path::new("custom.json")), exe_dir),
            exe_dir.join("custom.json")
        );
        let temp = tempfile::tempdir().unwrap();
        let absolute = temp.path().join("updater.json");
        assert_eq!(resolve_config_path(Some(&absolute), exe_dir), absolute);
    }

    #[test]
    fn cli_accepts_config_parameter() {
        let args = Args::try_parse_from(["crm_updater", "--config", "custom.json"])
            .expect("config argument should parse");
        assert_eq!(
            args.config.as_deref(),
            Some(std::path::Path::new("custom.json"))
        );
    }
}
