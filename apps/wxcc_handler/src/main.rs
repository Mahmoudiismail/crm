use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use crm_tool::manifest::{AppArg, AppManifest, ArgType};
use crm_tool::utils::{
    executable_dir, intercept_manifest, parse_log_level, setup_logging_with_levels, InterceptResult,
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};
use tracing::{error, info};
use wxcc_handler::wxcc::{auth, config::WxccConfig, data};

#[derive(Debug, Clone, Copy, ValueEnum)]
#[value(rename_all = "kebab-case")]
enum RunnerAction {
    ConfigInit,
    ConfigCheck,
    DataCollect,
}

#[derive(Debug, Parser)]
#[command(
    name = "wxcc_handler",
    version,
    about = "Webex Contact Center process handler"
)]
struct Cli {
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    /// Select an operation when launched by Runner.
    #[arg(long, value_enum)]
    action: Option<RunnerAction>,
    /// Queue relationship CSV destination (user details are exported beside it).
    #[arg(long, global = true)]
    output: Option<PathBuf>,
    /// Use the versioned stdin/stdout backend protocol when launched by Runner.
    #[arg(long, hide = true)]
    process_request: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
    Auth {
        #[command(subcommand)]
        command: AuthCommand,
    },
    Data {
        #[command(subcommand)]
        command: DataCommand,
    },
}

#[derive(Debug, Subcommand)]
enum ConfigCommand {
    Init,
    Check,
}

#[derive(Debug, Subcommand)]
enum AuthCommand {
    Login,
    Refresh,
    Status,
}

#[derive(Debug, Subcommand)]
enum DataCommand {
    Collect,
}

fn resolve_config_path(config: Option<&Path>, exe_dir: &Path) -> PathBuf {
    match config {
        Some(path) if path.is_absolute() => path.to_path_buf(),
        Some(path) => exe_dir.join(path),
        None => exe_dir.join("wxcc_config.json"),
    }
}

fn resolve_output_path(output: Option<&Path>, exe_dir: &Path) -> PathBuf {
    let Some(path) = output else {
        return exe_dir.join("wxcc_data.csv");
    };
    let raw_path = path.as_os_str().to_string_lossy();
    let explicitly_directory =
        raw_path.ends_with('/') || raw_path.ends_with('\\') || path.file_name().is_none();
    let resolved = if path.is_absolute() {
        path.to_path_buf()
    } else {
        exe_dir.join(path)
    };
    if explicitly_directory || resolved.is_dir() {
        resolved.join("wxcc_data.csv")
    } else {
        resolved
    }
}

fn get_manifest() -> AppManifest {
    let action_values = [
        ("config-init", RunnerAction::ConfigInit),
        ("config-check", RunnerAction::ConfigCheck),
        ("data-collect", RunnerAction::DataCollect),
    ];
    let action_options = action_values.iter().map(|(name, _)| *name);
    let depends_on = |values: &[&str]| {
        HashMap::from([(
            "--action".to_string(),
            values.iter().map(|v| (*v).to_string()).collect(),
        )])
    };
    AppManifest {
        plugin_api_version: Some(crm_tool::manifest::PROCESS_PLUGIN_API_VERSION),
        name: "Webex Contact Center Handler".into(),
        description: "Official-API process handler for Webex Contact Center.".into(),
        arguments: vec![
            AppArg::new("--config", ArgType::String),
            AppArg::new("--action", ArgType::List)
                .required(true)
                .options(action_options),
            AppArg::new("--output", ArgType::String).depends_on(depends_on(&["data-collect"])),
        ],
    }
}

fn command_from_runner_action(action: RunnerAction) -> Result<Command> {
    Ok(match action {
        RunnerAction::ConfigInit => Command::Config {
            command: ConfigCommand::Init,
        },
        RunnerAction::ConfigCheck => Command::Config {
            command: ConfigCommand::Check,
        },
        RunnerAction::DataCollect => Command::Data {
            command: DataCommand::Collect,
        },
    })
}

async fn run_process_request(config_arg: Option<&Path>) -> Result<()> {
    let request = crm_tool::process_contract::read_request(std::io::stdin().lock())
        .context("Invalid WXCC process request")?;
    let response = match request.operation.as_str() {
        "wxcc-user-get" => {
            let result = async {
                let user_id = request
                    .payload
                    .get("user_id")
                    .and_then(serde_json::Value::as_str)
                    .context("user_id is required")?;
                let exe_dir = executable_dir()?;
                let config_path = resolve_config_path(config_arg, &exe_dir);
                let config = WxccConfig::load(&config_path.to_string_lossy())?;
                data::get_wxcc_user(&config_path, config, user_id).await
            }
            .await;
            match result {
                Ok(user) => {
                    crm_tool::process_contract::ProcessResponse::success(request.request_id, user)
                }
                Err(error) => {
                    let mut response = crm_tool::process_contract::ProcessResponse::failure(
                        request.request_id,
                        "operation_failed",
                        "WxCC user details could not be retrieved",
                    );
                    if let Some(upstream) = error.downcast_ref::<data::WxccHttpError>() {
                        if let Some(process_error) = response.error.as_mut() {
                            process_error.code = "upstream_http_error".to_string();
                            process_error.message = upstream.to_string();
                            process_error.http_status = Some(upstream.status);
                            process_error.tracking_id = upstream.tracking_id.clone();
                        }
                    }
                    response
                },
            }
        }
        "wxcc-user-update" => {
            let result = async {
                let exe_dir = executable_dir()?;
                let config_path = resolve_config_path(config_arg, &exe_dir);
                let config = WxccConfig::load(&config_path.to_string_lossy())?;
                data::update_wxcc_user(&config_path, config, &request.payload).await
            }
            .await;
            match result {
                Ok(user) => {
                    crm_tool::process_contract::ProcessResponse::success(request.request_id, user)
                }
                Err(error) => {
                    let unknown = error.to_string().contains("outcome_unknown");
                    crm_tool::process_contract::ProcessResponse::failure(
                        request.request_id,
                        if unknown {
                            "outcome_unknown"
                        } else {
                            "operation_failed"
                        },
                        if unknown {
                            "WxCC update request may have reached the service; refresh the user before retrying"
                        } else {
                            "WxCC user update failed"
                        },
                    )
                }
            }
        }

        "webex-user-licenses-assign" => {
            let result = async {
                let exe_dir = executable_dir()?;
                let config_path = resolve_config_path(config_arg, &exe_dir);
                let config = WxccConfig::load(&config_path.to_string_lossy())?;
                data::assign_webex_user_licenses(&config_path, config, &request.payload).await
            }
            .await;
            match result {
                Ok(data) => {
                    crm_tool::process_contract::ProcessResponse::success(request.request_id, data)
                }
                Err(error) => {
                    let unknown = error.to_string().contains("outcome_unknown");
                    crm_tool::process_contract::ProcessResponse::failure(
                        request.request_id,
                        if unknown {
                            "outcome_unknown"
                        } else {
                            "operation_failed"
                        },
                        if unknown {
                            "Webex license assignment may have reached the service; read the user and license state before retrying"
                        } else {
                            "Webex license assignment failed; refresh the user and license state before retrying"
                        },
                    )
                }
            }
        }

        "webex-user-create" => {
            let result = async {
                let exe_dir = executable_dir()?;
                let config_path = resolve_config_path(config_arg, &exe_dir);
                let config = WxccConfig::load(&config_path.to_string_lossy())?;
                data::create_webex_org_user(&config_path, config, &request.payload).await
            }
            .await;
            match result {
                Ok(data) => {
                    crm_tool::process_contract::ProcessResponse::success(request.request_id, data)
                }
                Err(error) => {
                    let unknown = error.to_string().contains("outcome_unknown");
                    crm_tool::process_contract::ProcessResponse::failure(
                    request.request_id, if unknown { "outcome_unknown" } else { "operation_failed" },
                    "Webex organization user creation failed; check remote state before retrying"
                    )
                }
            }
        }
        "webex-user-update" => {
            let result = async {
                let exe_dir = executable_dir()?;
                let config_path = resolve_config_path(config_arg, &exe_dir);
                let config = WxccConfig::load(&config_path.to_string_lossy())?;
                data::update_webex_org_user(&config_path, config, &request.payload).await
            }
            .await;
            match result {
                Ok(data) => {
                    crm_tool::process_contract::ProcessResponse::success(request.request_id, data)
                }
                Err(error) => {
                    let unknown = error.to_string().contains("outcome_unknown");
                    crm_tool::process_contract::ProcessResponse::failure(
                        request.request_id,
                        if unknown {
                            "outcome_unknown"
                        } else {
                            "operation_failed"
                        },
                        "Webex organization user update failed",
                    )
                }
            }
        }
        "webex-user-status" => {
            let result = async {
                let exe_dir = executable_dir()?;
                let config_path = resolve_config_path(config_arg, &exe_dir);
                let config = WxccConfig::load(&config_path.to_string_lossy())?;
                data::set_webex_org_user_status(&config_path, config, &request.payload).await
            }
            .await;
            match result {
                Ok(data) => {
                    crm_tool::process_contract::ProcessResponse::success(request.request_id, data)
                }
                Err(error) => {
                    let unknown = error.to_string().contains("outcome_unknown");
                    crm_tool::process_contract::ProcessResponse::failure(
                        request.request_id,
                        if unknown {
                            "outcome_unknown"
                        } else {
                            "operation_failed"
                        },
                        "Webex organization user status update failed",
                    )
                }
            }
        }

        "webex-locations-list"
            if request
                .payload
                .as_object()
                .is_some_and(|payload| payload.is_empty()) =>
        {
            let result = async {
                let exe_dir = executable_dir()?;
                let config_path = resolve_config_path(config_arg, &exe_dir);
                let config = WxccConfig::load(&config_path.to_string_lossy())?;
                data::collect_webex_locations(&config_path, config).await
            }
            .await;
            match result {
                Ok(data) => {
                    crm_tool::process_contract::ProcessResponse::success(request.request_id, data)
                }
                Err(_) => crm_tool::process_contract::ProcessResponse::failure(
                    request.request_id,
                    "operation_failed",
                    "Webex locations inventory could not be collected",
                ),
            }
        }
        "webex-locations-list" => crm_tool::process_contract::ProcessResponse::failure(
            request.request_id,
            "invalid_payload",
            "webex-locations-list does not accept payload fields",
        ),
        "webex-workspaces-list"
            if request
                .payload
                .as_object()
                .is_some_and(|payload| payload.is_empty()) =>
        {
            let result = async {
                let exe_dir = executable_dir()?;
                let config_path = resolve_config_path(config_arg, &exe_dir);
                let config = WxccConfig::load(&config_path.to_string_lossy())?;
                data::collect_webex_workspaces(&config_path, config).await
            }
            .await;
            match result {
                Ok(data) => {
                    crm_tool::process_contract::ProcessResponse::success(request.request_id, data)
                }
                Err(_) => crm_tool::process_contract::ProcessResponse::failure(
                    request.request_id,
                    "operation_failed",
                    "Webex workspaces inventory could not be collected",
                ),
            }
        }
        "webex-workspaces-list" => crm_tool::process_contract::ProcessResponse::failure(
            request.request_id,
            "invalid_payload",
            "webex-workspaces-list does not accept payload fields",
        ),
        "webex-places-list"
            if request
                .payload
                .as_object()
                .is_some_and(|payload| payload.is_empty()) =>
        {
            let result = async {
                let exe_dir = executable_dir()?;
                let config_path = resolve_config_path(config_arg, &exe_dir);
                let config = WxccConfig::load(&config_path.to_string_lossy())?;
                data::collect_webex_places(&config_path, config).await
            }
            .await;
            match result {
                Ok(data) => {
                    crm_tool::process_contract::ProcessResponse::success(request.request_id, data)
                }
                Err(_) => crm_tool::process_contract::ProcessResponse::failure(
                    request.request_id,
                    "operation_failed",
                    "Webex places inventory could not be collected",
                ),
            }
        }
        "webex-places-list" => crm_tool::process_contract::ProcessResponse::failure(
            request.request_id,
            "invalid_payload",
            "webex-places-list does not accept payload fields",
        ),

        "webex-licenses-list"
            if request
                .payload
                .as_object()
                .is_some_and(|payload| payload.is_empty()) =>
        {
            let result = async {
                let exe_dir = executable_dir()?;
                let config_path = resolve_config_path(config_arg, &exe_dir);
                let config = WxccConfig::load(&config_path.to_string_lossy())?;
                data::collect_webex_licenses(&config_path, config).await
            }
            .await;
            match result {
                Ok(licenses) => crm_tool::process_contract::ProcessResponse::success(
                    request.request_id,
                    licenses,
                ),
                Err(_) => crm_tool::process_contract::ProcessResponse::failure(
                    request.request_id,
                    "operation_failed",
                    "Webex organization license inventory could not be collected",
                ),
            }
        }
        "webex-licenses-list" => crm_tool::process_contract::ProcessResponse::failure(
            request.request_id,
            "invalid_payload",
            "webex-licenses-list does not accept payload fields",
        ),

        "webex-org-users-list"
            if request
                .payload
                .as_object()
                .is_some_and(|payload| payload.is_empty()) =>
        {
            let result = async {
                let exe_dir = executable_dir()?;
                let config_path = resolve_config_path(config_arg, &exe_dir);
                let config = WxccConfig::load(&config_path.to_string_lossy())?;
                data::collect_webex_org_users(&config_path, config).await
            }
            .await;
            match result {
                Ok(users) => {
                    crm_tool::process_contract::ProcessResponse::success(request.request_id, users)
                }
                Err(_) => crm_tool::process_contract::ProcessResponse::failure(
                    request.request_id,
                    "operation_failed",
                    "Webex organization user inventory could not be collected",
                ),
            }
        }
        "webex-org-users-list" => crm_tool::process_contract::ProcessResponse::failure(
            request.request_id,
            "invalid_payload",
            "webex-org-users-list does not accept payload fields",
        ),
        "wxcc-inventory"
            if request
                .payload
                .as_object()
                .is_some_and(|payload| payload.is_empty()) =>
        {
            let result = async {
                let exe_dir = executable_dir()?;
                let config_path = resolve_config_path(config_arg, &exe_dir);
                let config = WxccConfig::load(&config_path.to_string_lossy())?;
                data::collect_inventory(&config_path, config).await
            }
            .await;
            match result {
                Ok(inventory) => crm_tool::process_contract::ProcessResponse::success(
                    request.request_id,
                    inventory,
                ),
                Err(_) => crm_tool::process_contract::ProcessResponse::failure(
                    request.request_id,
                    "operation_failed",
                    "WxCC Contact Center inventory could not be collected",
                ),
            }
        }
        "wxcc-inventory" => crm_tool::process_contract::ProcessResponse::failure(
            request.request_id,
            "invalid_payload",
            "wxcc-inventory does not accept payload fields",
        ),
        _ => crm_tool::process_contract::ProcessResponse::failure(
            request.request_id,
            "unsupported_operation",
            "The requested WXCC process operation is not supported",
        ),
    };
    crm_tool::process_contract::write_response(std::io::stdout().lock(), &response)
        .context("Could not write WXCC process response")?;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let result = main_inner().await;
    if let Err(error) = &result {
        tracing::error!(error = %format!("{error:#}"), "WXCC Handler terminated with an error");
        eprintln!("WXCC Handler terminated with an error: {error:#}");
    }
    result
}

async fn main_inner() -> Result<()> {
    if crm_tool::utils::print_build_info_if_requested("wxcc_handler") {
        return Ok(());
    }
    if let InterceptResult::ExitSuccessfully = intercept_manifest(get_manifest()) {
        return Ok(());
    }
    let cli = Cli::parse();
    if cli.process_request {
        return run_process_request(cli.config.as_deref()).await;
    }
    let command = match cli.action {
        Some(action) if cli.command.is_none() => command_from_runner_action(action)?,
        Some(_) => anyhow::bail!("Use either --action or a CLI subcommand, not both"),
        None => cli
            .command
            .context("An operation is required. Use --help to see available commands.")?,
    };
    let exe_dir = executable_dir()?;
    let config_path = resolve_config_path(cli.config.as_deref(), &exe_dir);
    let config = WxccConfig::load(&config_path.to_string_lossy())
        .context("Failed to load WXCC Handler configuration")?;
    let _guard = setup_logging_with_levels(
        "wxcc_handler",
        parse_log_level(&config.log_stdout_level)?,
        parse_log_level(&config.log_file_level)?,
    )
    .context("Failed to initialize WXCC Handler logging")?;
    info!("WXCC Handler command started");

    let result = match command {
        Command::Config {
            command: ConfigCommand::Init,
        } => {
            println!("Configuration is ready: {}", config_path.display());
            Ok(())
        }
        Command::Config {
            command: ConfigCommand::Check,
        } => {
            config.validate(false)?;
            println!("Configuration is valid.");
            Ok(())
        }
        Command::Auth {
            command: AuthCommand::Login,
        } => {
            auth::login(&config_path, config).await?;
            Ok(())
        }
        Command::Auth {
            command: AuthCommand::Refresh,
        } => {
            auth::refresh_token(&config_path, config).await?;
            println!("Webex access token refreshed and saved.");
            Ok(())
        }
        Command::Auth {
            command: AuthCommand::Status,
        } => {
            if config.has_access_token() {
                println!(
                    "Authorized; access token expiry (Unix UTC): {}.",
                    config.access_token_expires_at.unwrap_or_default()
                );
            } else if config.refresh_token.is_some() {
                println!("Refresh token is present; an access token refresh is required.");
            } else {
                println!("Not authorized. Run wxcc_handler auth login.");
            }
            Ok(())
        }
        Command::Data {
            command: DataCommand::Collect,
        } => {
            let output_path = resolve_output_path(cli.output.as_deref(), &exe_dir);
            info!(output_path = %output_path.display(), "Resolved WXCC CSV output destination");
            let rows = data::collect_to_csv(&config_path, config, &output_path).await?;
            let users_path = data::users_output_path(&output_path);
            println!(
                "Data collection completed: {rows} queue relationship rows exported to {} and all user records exported to {}",
                output_path.display(),
                users_path.display()
            );
            Ok(())
        }
    };
    if let Err(err) = result {
        error!("Command failed: {err:#}");
        return Err(err);
    }
    info!("WXCC Handler command completed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn hidden_process_request_flag_preserves_existing_cli() {
        let cli = Cli::try_parse_from(["wxcc_handler", "--process-request"]).unwrap();
        assert!(cli.process_request);
        assert!(cli.action.is_none());
        assert!(cli.command.is_none());
    }

    #[test]
    fn process_request_flag_accepts_registered_config_path() {
        let cli =
            Cli::try_parse_from(["wxcc_handler", "--process-request", "--config", "wxcc.json"])
                .unwrap();
        assert!(cli.process_request);
        assert_eq!(cli.config.as_deref(), Some(Path::new("wxcc.json")));
    }

    #[test]
    fn runner_manifest_exposes_only_noninteractive_operations() {
        let manifest = get_manifest();
        let action = manifest
            .arguments
            .iter()
            .find(|arg| arg.name == "--action")
            .unwrap();
        assert!(action.required);
        assert_eq!(
            action.options.as_ref().unwrap(),
            &vec!["config-init", "config-check", "data-collect"]
        );
        assert!(manifest
            .arguments
            .iter()
            .all(|arg| arg.name != "--code" && arg.name != "--state"));
        assert!(manifest.validate().is_ok());
    }

    #[test]
    fn runner_data_collection_action_maps_to_existing_operation() {
        let cli = Cli::try_parse_from([
            "wxcc_handler",
            "--action",
            "data-collect",
            "--output",
            "out.csv",
        ])
        .unwrap();
        assert!(matches!(
            command_from_runner_action(cli.action.unwrap()).unwrap(),
            Command::Data {
                command: DataCommand::Collect
            }
        ));
        assert_eq!(cli.output.as_deref(), Some(Path::new("out.csv")));
    }

    #[test]
    fn cli_keeps_interactive_login_command() {
        let cli = Cli::try_parse_from(["wxcc_handler", "auth", "login"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Command::Auth {
                command: AuthCommand::Login
            })
        ));
    }

    #[test]
    fn cli_no_longer_exposes_manual_oauth_url_or_code_exchange_commands() {
        assert!(Cli::try_parse_from(["wxcc_handler", "auth", "authorize-url"]).is_err());
        assert!(Cli::try_parse_from([
            "wxcc_handler",
            "auth",
            "exchange-code",
            "--code",
            "c",
            "--state",
            "s"
        ])
        .is_err());
    }

    #[test]
    fn help_exposes_runner_action_and_cli_subcommands() {
        let help = Cli::command().render_help().to_string();
        assert!(
            help.contains("--action")
                && help.contains("config")
                && help.contains("auth")
                && help.contains("data")
        );
    }

    #[test]
    fn relative_and_default_config_paths_use_executable_directory() {
        let base = Path::new("C:/apps/wxcc");
        assert_eq!(
            resolve_config_path(Some(Path::new("settings.json")), base),
            base.join("settings.json")
        );
        assert_eq!(
            resolve_config_path(None, base),
            base.join("wxcc_config.json")
        );
    }

    #[test]
    fn output_paths_default_to_executable_directory_and_preserve_absolute_paths() {
        let base = Path::new("C:/apps/wxcc");
        assert_eq!(resolve_output_path(None, base), base.join("wxcc_data.csv"));
        assert_eq!(
            resolve_output_path(Some(Path::new("reports/data.csv")), base),
            base.join("reports/data.csv")
        );
        let absolute = PathBuf::from("C:/exports/data.csv");
        assert_eq!(resolve_output_path(Some(&absolute), base), absolute);
    }

    #[test]
    fn output_directory_arguments_append_the_default_csv_filename() {
        let temp = tempfile::tempdir().unwrap();
        let exe_dir = temp.path();
        let existing_directory = exe_dir.join("WebeX_Windows");
        std::fs::create_dir_all(&existing_directory).unwrap();
        assert_eq!(
            resolve_output_path(Some(&existing_directory), exe_dir),
            existing_directory.join("wxcc_data.csv")
        );
        assert_eq!(
            resolve_output_path(Some(Path::new("new_reports/")), exe_dir),
            exe_dir.join("new_reports").join("wxcc_data.csv")
        );
        assert_eq!(
            resolve_output_path(Some(Path::new("")), exe_dir),
            exe_dir.join("wxcc_data.csv")
        );
    }

    #[test]
    fn absolute_config_path_is_preserved() {
        let path = if cfg!(windows) {
            PathBuf::from("C:/data/wxcc.json")
        } else {
            PathBuf::from("/data/wxcc.json")
        };
        assert_eq!(resolve_config_path(Some(&path), Path::new(".")), path);
    }
}
