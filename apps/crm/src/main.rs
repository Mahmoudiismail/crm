use anyhow::Result;
use clap::Parser;
use crm_app::crm;
use crm_tool::manifest::{AppArg, AppManifest, ArgType};
use crm_tool::process_contract::{read_request, write_response, ProcessResponse};
use crm_tool::utils::{executable_dir, parse_log_level, setup_logging_with_levels};
use tracing::info;

#[derive(Parser)]
#[command(name = "crm", about = "CRM One-Shot Fetcher")]
struct CrmCliOptions {
    #[arg(long, value_delimiter = ',', default_value = "tickets")]
    report: Vec<String>,
    #[arg(long)]
    config: Option<String>,
    #[arg(long)]
    start_date: Option<String>,
    #[arg(long)]
    end_date: Option<String>,
    #[arg(long)]
    custom_download_folder: Option<String>,
    #[arg(long, value_delimiter = ',')]
    ticket_status: Vec<String>,
    #[arg(long, value_delimiter = ',')]
    lead_status: Vec<String>,
    #[arg(long)]
    branch: Option<String>,
    #[arg(long, hide = true)]
    manifest: bool,
    #[arg(long, hide = true)]
    process_request: bool,
}

use anyhow::Context;

#[tokio::main]
async fn main() -> Result<()> {
    let result = main_inner().await;
    if let Err(error) = &result {
        tracing::error!(error = %format!("{error:#}"), "CRM application terminated with an error");
        eprintln!("CRM application terminated with an error: {error:#}");
    }
    result
}

async fn main_inner() -> Result<()> {
    if crm_tool::utils::print_build_info_if_requested("crm") {
        return Ok(());
    }
    let options = CrmCliOptions::parse();
    if options.process_request {
        return run_process_request(options.config.as_deref()).await;
    }
    if options.manifest {
        let manifest = build_manifest(options.config.as_deref()).await?;
        println!("{}", serde_json::to_string(&manifest)?);
        return Ok(());
    }
    run_crm_startup(options).await
}

async fn run_process_request(config_arg: Option<&str>) -> Result<()> {
    let request = read_request(std::io::stdin().lock())?;
    let response = match request.operation.as_str() {
        "crm-users-list"
            if request
                .payload
                .as_object()
                .is_some_and(|payload| payload.is_empty()) =>
        {
            match fetch_crm_users(config_arg).await {
                Ok(users) => ProcessResponse::success(
                    request.request_id,
                    serde_json::json!({"count": users.len(), "users": users}),
                ),
                Err(error) => {
                    tracing::error!("CRM user inventory operation failed: {:#}", error);
                    ProcessResponse::failure(
                        request.request_id,
                        "operation_failed",
                        "CRM user inventory operation failed",
                    )
                }
            }
        }
        "crm-tickets-list" | "crm-leads-list" => {
            let record_type = if request.operation == "crm-tickets-list" {
                "tickets"
            } else {
                "leads"
            };
            match serde_json::from_value::<crm_app::crm::gui_fetcher::CrmRecordFilters>(
                request.payload.clone(),
            ) {
                Ok(filters) => match fetch_crm_records(config_arg, record_type, filters).await {
                    Ok(records) => ProcessResponse::success(
                        request.request_id,
                        serde_json::json!({"count": records.len(), "records": records}),
                    ),
                    Err(error) => {
                        tracing::error!(
                            "CRM {} inventory operation failed: {:#}",
                            record_type,
                            error
                        );
                        ProcessResponse::failure(
                            request.request_id,
                            "operation_failed",
                            "CRM record listing operation failed",
                        )
                    }
                },
                Err(_) => ProcessResponse::failure(
                    request.request_id,
                    "invalid_payload",
                    "CRM record filters are invalid",
                ),
            }
        }
        "crm-calls-list" => {
            match serde_json::from_value::<crm_app::crm::gui_fetcher::CrmCallFilters>(
                request.payload.clone(),
            ) {
                Ok(filters) => match fetch_crm_calls_inventory(config_arg, filters).await {
                    Ok(records) => ProcessResponse::success(
                        request.request_id,
                        serde_json::json!({"count": records.len(), "records": records}),
                    ),
                    Err(error) => {
                        tracing::error!("CRM Calls inventory operation failed: {:#}", error);
                        ProcessResponse::failure(
                            request.request_id,
                            "operation_failed",
                            "CRM Calls inventory operation failed",
                        )
                    }
                },
                Err(_) => ProcessResponse::failure(
                    request.request_id,
                    "invalid_payload",
                    "CRM Calls filters are invalid",
                ),
            }
        }
        "crm-master-menus-list"
        | "crm-assignment-rules-list"
        | "crm-assignment-rule-get"
        | "crm-assignment-rule-create"
        | "crm-assignment-rule-update"
        | "crm-facebook-forms-list"
        | "crm-facebook-form-toggle"
        | "crm-facebook-form-branch"
        | "crm-user-create"
        | "crm-user-update"
        | "crm-agent-profile-update"
        | "crm-users-bulk-update"
        | "crm-bulk-ticket-update"
        | "crm-bulk-call-update"
        | "crm-call-event-options" => {
            match fetch_crm_auxiliary_operation(
                config_arg,
                request.operation.as_str(),
                &request.payload,
            )
            .await
            {
                Ok(data) => ProcessResponse::success(request.request_id, data),
                Err(error) => {
                    tracing::error!(
                        "CRM Manager operation {} failed: {:#}",
                        request.operation,
                        error
                    );
                    ProcessResponse::failure(
                        request.request_id,
                        "operation_failed",
                        "CRM Manager API operation failed",
                    )
                }
            }
        }
        "crm-calls-report"
            if request
                .payload
                .as_object()
                .is_some_and(|payload| payload.is_empty()) =>
        {
            match fetch_crm_calls_report(config_arg).await {
                Ok(files) => ProcessResponse::success(
                    request.request_id,
                    serde_json::json!({"count": files.len(), "files": files}),
                ),
                Err(error) => {
                    tracing::error!("CRM Calls report operation failed: {:#}", error);
                    ProcessResponse::failure(
                        request.request_id,
                        "operation_failed",
                        "CRM Calls report download failed",
                    )
                }
            }
        }
        "crm-users-list" | "crm-calls-report" => ProcessResponse::failure(
            request.request_id,
            "invalid_payload",
            "CRM list operations do not accept payload fields",
        ),
        _ => ProcessResponse::failure(
            request.request_id,
            "unsupported_operation",
            "The requested CRM process operation is not supported",
        ),
    };
    write_response(std::io::stdout().lock(), &response)?;
    Ok(())
}

async fn fetch_crm_users(config_arg: Option<&str>) -> Result<Vec<serde_json::Value>> {
    let exe_dir = executable_dir()?;
    let config_path = resolve_config_path(config_arg, &exe_dir);
    let config_path_str = config_path.to_string_lossy();
    let mut config = crm_app::crm::config::AppConfig::load(&config_path_str)
        .context("Failed to load CRM configuration")?;
    config
        .validate()
        .context("CRM configuration validation failed")?;
    if !config.gui {
        anyhow::bail!("CRM GUI API mode must be enabled to list users");
    }

    let mut builder = reqwest::Client::builder();
    if config.no_verify_ssl {
        builder = builder.danger_accept_invalid_certs(true);
    }
    let client = builder.build().context("Failed to build CRM HTTP client")?;
    crm_app::crm::auth::ensure_authenticated(&mut config, &client, false)
        .await
        .context("CRM authentication failed")?;
    config.save(&config_path_str)?;

    let shared_config = std::sync::Arc::new(tokio::sync::Mutex::new(config));
    let users = crm_app::crm::gui_fetcher::list_crm_users(shared_config.clone(), &client).await?;
    let refreshed_config = shared_config.lock().await;
    refreshed_config.save(&config_path_str)?;
    Ok(users)
}

async fn fetch_crm_records(
    config_arg: Option<&str>,
    record_type: &str,
    filters: crm_app::crm::gui_fetcher::CrmRecordFilters,
) -> Result<Vec<serde_json::Value>> {
    let exe_dir = executable_dir()?;
    let config_path = resolve_config_path(config_arg, &exe_dir);
    let config_path_str = config_path.to_string_lossy();
    let mut config = crm_app::crm::config::AppConfig::load(&config_path_str)
        .context("Failed to load CRM configuration")?;
    config
        .validate()
        .context("CRM configuration validation failed")?;
    if !config.gui {
        anyhow::bail!("CRM GUI API mode must be enabled to list records");
    }
    let mut builder = reqwest::Client::builder();
    if config.no_verify_ssl {
        builder = builder.danger_accept_invalid_certs(true);
    }
    let client = builder.build().context("Failed to build CRM HTTP client")?;
    crm_app::crm::auth::ensure_authenticated(&mut config, &client, false)
        .await
        .context("CRM authentication failed")?;
    config.save(&config_path_str)?;
    let shared_config = std::sync::Arc::new(tokio::sync::Mutex::new(config));
    let records = crm_app::crm::gui_fetcher::list_crm_records_with_filters(
        shared_config.clone(),
        &client,
        record_type,
        filters,
    )
    .await?;
    let refreshed_config = shared_config.lock().await;
    refreshed_config.save(&config_path_str)?;
    Ok(records)
}
async fn fetch_crm_calls_inventory(
    config_arg: Option<&str>,
    filters: crm_app::crm::gui_fetcher::CrmCallFilters,
) -> Result<Vec<serde_json::Value>> {
    let exe_dir = executable_dir()?;
    let config_path = resolve_config_path(config_arg, &exe_dir);
    let config_path_str = config_path.to_string_lossy();
    let mut config = crm_app::crm::config::AppConfig::load(&config_path_str)
        .context("Failed to load CRM configuration")?;
    config
        .validate()
        .context("CRM configuration validation failed")?;
    if !config.gui {
        anyhow::bail!("CRM GUI API mode must be enabled to list Calls");
    }
    let mut builder = reqwest::Client::builder();
    if config.no_verify_ssl {
        builder = builder.danger_accept_invalid_certs(true);
    }
    let client = builder.build().context("Failed to build CRM HTTP client")?;
    crm_app::crm::auth::ensure_authenticated(&mut config, &client, false)
        .await
        .context("CRM authentication failed")?;
    config.save(&config_path_str)?;
    let shared = std::sync::Arc::new(tokio::sync::Mutex::new(config));
    let records =
        crm_app::crm::gui_fetcher::list_crm_calls(shared.clone(), &client, filters).await?;
    let refreshed = shared.lock().await;
    refreshed.save(&config_path_str)?;
    Ok(records)
}

async fn fetch_crm_auxiliary_operation(
    config_arg: Option<&str>,
    operation: &str,
    payload: &serde_json::Value,
) -> Result<serde_json::Value> {
    let exe_dir = executable_dir()?;
    let config_path = resolve_config_path(config_arg, &exe_dir);
    let config_path_str = config_path.to_string_lossy();
    let mut config = crm_app::crm::config::AppConfig::load(&config_path_str)
        .context("Failed to load CRM configuration")?;
    config
        .validate()
        .context("CRM configuration validation failed")?;
    if !config.gui {
        anyhow::bail!("CRM GUI API mode must be enabled for CRM Manager operations");
    }
    let mut builder = reqwest::Client::builder();
    if config.no_verify_ssl {
        builder = builder.danger_accept_invalid_certs(true);
    }
    let client = builder.build().context("Failed to build CRM HTTP client")?;
    crm_app::crm::auth::ensure_authenticated(&mut config, &client, false)
        .await
        .context("CRM authentication failed")?;
    config.save(&config_path_str)?;
    let shared = std::sync::Arc::new(tokio::sync::Mutex::new(config));
    let result = match operation {
        "crm-master-menus-list" => {
            if !payload.as_object().is_some_and(|o| o.is_empty()) {
                anyhow::bail!("Master menu lookup does not accept filters");
            }
            crm_app::crm::gui_fetcher::list_crm_master_menus(shared.clone(), &client).await?
        }
        "crm-assignment-rules-list" => {
            if !payload.as_object().is_some_and(|o| o.is_empty()) {
                anyhow::bail!("Assignment Rules list does not accept filters");
            }
            serde_json::Value::Array(
                crm_app::crm::gui_fetcher::list_crm_assignment_rules(shared.clone(), &client)
                    .await?,
            )
        }
        "crm-assignment-rule-get" => {
            let id = payload
                .get("id")
                .and_then(serde_json::Value::as_str)
                .context("Assignment Rule ID is required")?;
            crm_app::crm::gui_fetcher::get_crm_assignment_rule(shared.clone(), &client, id).await?
        }
        "crm-assignment-rule-create" => {
            crm_app::crm::gui_fetcher::create_crm_assignment_rule(shared.clone(), &client, payload)
                .await?
        }
        "crm-assignment-rule-update" => {
            let id = payload
                .get("id")
                .and_then(serde_json::Value::as_str)
                .context("Assignment Rule ID is required")?;
            let routes = payload
                .get("routes")
                .context("Assignment Rule routes are required")?;
            crm_app::crm::gui_fetcher::update_crm_assignment_rule(
                shared.clone(),
                &client,
                id,
                &serde_json::json!({"routes": routes}),
            )
            .await?
        }
        "crm-facebook-forms-list" => {
            if !payload.as_object().is_some_and(|o| o.is_empty()) {
                anyhow::bail!("Facebook Forms list does not accept filters");
            }
            crm_app::crm::gui_fetcher::list_crm_facebook_forms(shared.clone(), &client).await?
        }
        "crm-facebook-form-toggle" => {
            let id = payload
                .get("form_id")
                .and_then(serde_json::Value::as_str)
                .context("Facebook form ID is required")?;
            let enabled = payload
                .get("is_enabled")
                .and_then(serde_json::Value::as_bool)
                .context("Facebook form enabled state is required")?;
            crm_app::crm::gui_fetcher::toggle_crm_facebook_form(
                shared.clone(),
                &client,
                id,
                enabled,
            )
            .await?
        }
        "crm-facebook-form-branch" => {
            let id = payload
                .get("form_id")
                .and_then(serde_json::Value::as_str)
                .context("Facebook form ID is required")?;
            let branch = payload.get("branch_id").and_then(serde_json::Value::as_str);
            crm_app::crm::gui_fetcher::set_crm_facebook_form_branch(
                shared.clone(),
                &client,
                id,
                branch,
            )
            .await?
        }
        "crm-user-create" => {
            crm_app::crm::gui_fetcher::create_crm_user(shared.clone(), &client, payload).await?
        }
        "crm-user-update" => {
            let id = payload
                .get("id")
                .and_then(serde_json::Value::as_str)
                .context("CRM user ID is required")?;
            let body = payload
                .get("body")
                .context("CRM user update body is required")?;
            crm_app::crm::gui_fetcher::update_crm_user(shared.clone(), &client, id, body).await?
        }
        "crm-agent-profile-update" => {
            let id = payload
                .get("id")
                .and_then(serde_json::Value::as_str)
                .context("CRM agent profile ID is required")?;
            let body = payload
                .get("body")
                .context("CRM agent profile body is required")?;
            crm_app::crm::gui_fetcher::update_crm_agent_profile(shared.clone(), &client, id, body)
                .await?
        }
        "crm-users-bulk-update" => {
            let updates = payload
                .get("updates")
                .and_then(serde_json::Value::as_array)
                .context("CRM bulk update requires an updates array")?;
            let mut results = Vec::with_capacity(updates.len());
            let mut updated = 0usize;
            let mut failed = 0usize;
            for item in updates {
                let id = item
                    .get("user_id")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let mut errors = Vec::new();
                if let Some(body) = item.get("user_update").filter(|body| body.is_object()) {
                    if let Err(error) = crm_app::crm::gui_fetcher::update_crm_user(
                        shared.clone(),
                        &client,
                        id,
                        body,
                    )
                    .await
                    {
                        errors.push(format!("user: {error:#}"));
                    }
                }
                if let (Some(profile_id), Some(body)) = (
                    item.get("agent_profile_id")
                        .and_then(serde_json::Value::as_str),
                    item.get("agent_profile_update")
                        .filter(|body| body.is_object()),
                ) {
                    if let Err(error) = crm_app::crm::gui_fetcher::update_crm_agent_profile(
                        shared.clone(),
                        &client,
                        profile_id,
                        body,
                    )
                    .await
                    {
                        errors.push(format!("agent_profile: {error:#}"));
                    }
                }
                let success = errors.is_empty();
                if success {
                    updated += 1;
                } else {
                    failed += 1;
                }
                results.push(serde_json::json!({
                    "user_id": id,
                    "success": success,
                    "errors": errors
                }));
            }
            serde_json::json!({"updated": updated, "failed": failed, "results": results})
        }
        "crm-call-event-options" => {
            if !payload.as_object().is_some_and(|object| object.is_empty()) {
                anyhow::bail!("Call event option lookup does not accept filters");
            }
            crm_app::crm::gui_fetcher::list_crm_call_event_options(shared.clone(), &client).await?
        }
        "crm-bulk-ticket-update" => {
            crm_app::crm::gui_fetcher::bulk_update_crm_tickets(shared.clone(), &client, payload)
                .await?
        }
        "crm-bulk-call-update" => {
            crm_app::crm::gui_fetcher::bulk_update_crm_calls(shared.clone(), &client, payload)
                .await?
        }
        _ => anyhow::bail!("Unsupported CRM Manager operation"),
    };
    let refreshed = shared.lock().await;
    refreshed.save(&config_path_str)?;
    Ok(result)
}

async fn fetch_crm_calls_report(config_arg: Option<&str>) -> Result<Vec<String>> {
    let exe_dir = executable_dir()?;
    let config_path = resolve_config_path(config_arg, &exe_dir);
    let config_path_str = config_path.to_string_lossy();
    let mut config = crm_app::crm::config::AppConfig::load(&config_path_str)
        .context("Failed to load CRM configuration")?;
    config
        .validate()
        .context("CRM configuration validation failed")?;
    if !config.download_csv {
        anyhow::bail!("CRM download_csv must be enabled to generate a Calls report");
    }

    let download_dir = match config
        .custom_download_folder
        .as_deref()
        .filter(|path| !path.trim().is_empty())
    {
        Some(path) => {
            let configured = std::path::PathBuf::from(path);
            if configured.is_absolute() {
                configured
            } else {
                exe_dir.join(configured)
            }
        }
        None => exe_dir.join("Downloads"),
    };
    tokio::fs::create_dir_all(&download_dir)
        .await
        .context("Failed to create CRM report download directory")?;

    let mut builder = reqwest::Client::builder();
    if config.no_verify_ssl {
        builder = builder.danger_accept_invalid_certs(true);
    }
    let client = builder.build().context("Failed to build CRM HTTP client")?;
    crm_app::crm::auth::ensure_authenticated(&mut config, &client, false)
        .await
        .context("CRM authentication failed")?;
    config.save(&config_path_str)?;

    let shared_config = std::sync::Arc::new(tokio::sync::Mutex::new(config));
    crm_app::crm::fetcher::fetch_reports(
        shared_config.clone(),
        &client,
        vec!["calls".to_string()],
        &download_dir,
        &[],
        &[],
        &[],
    )
    .await
    .context("Failed to fetch the existing CRM Calls report")?;

    let refreshed_config = shared_config.lock().await;
    refreshed_config.save(&config_path_str)?;
    drop(refreshed_config);

    let mut files = Vec::new();
    let mut entries = tokio::fs::read_dir(&download_dir)
        .await
        .context("Failed to list CRM report download directory")?;
    while let Some(entry) = entries.next_entry().await? {
        let file_name = entry.file_name().to_string_lossy().into_owned();
        if file_name.starts_with("call_logs_")
            && file_name.to_ascii_lowercase().ends_with(".csv")
            && entry.file_type().await?.is_file()
        {
            files.push(file_name);
        }
    }
    files.sort();
    if files.is_empty() {
        anyhow::bail!("CRM Calls report completed without a downloadable call_logs_*.csv file");
    }
    Ok(files)
}

async fn run_crm_startup(options: CrmCliOptions) -> Result<()> {
    let branch_selection = parse_branch_selection(options.branch.as_deref())?;
    let exe_dir = executable_dir()?;
    let config_path = resolve_config_path(options.config.as_deref(), &exe_dir);

    // Load config to grab logging levels early
    let config_path_str = config_path.to_string_lossy();
    let mut config = crm_app::crm::config::AppConfig::load(&config_path_str)
        .context("Failed to load application configuration")?;

    config
        .validate()
        .context("Configuration validation failed")?;

    let _log_guard = setup_logging_with_levels(
        "crm",
        parse_log_level(&config.log_stdout_level)?,
        parse_log_level(&config.log_file_level)?,
    )
    .context("Failed to initialize logging")?;

    info!("Loaded config: {:#?}", config);
    info!("==================================================");
    info!("CRM - One-shot run started");
    info!("==================================================");

    let start_date = options.start_date.clone();
    let end_date = options.end_date.clone();

    crm::run_once(
        &mut config,
        &config_path,
        &options.report,
        start_date,
        end_date,
        options.custom_download_folder,
        options.ticket_status,
        options.lead_status,
        branch_selection,
    )
    .await?;

    info!("CRM - One-shot run completed successfully");
    Ok(())
}

// Runner sends new MultiList values as JSON arrays; comma-separated and single values remain backward compatible.
fn parse_branch_selection(value: Option<&str>) -> Result<Vec<String>> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(Vec::new());
    };

    let selected = if value.starts_with('[') {
        serde_json::from_str::<Vec<String>>(value)
            .context("Invalid JSON array supplied to --branch")?
    } else {
        value.split(',').map(str::to_string).collect()
    };

    Ok(selected
        .into_iter()
        .map(|branch| branch.trim().to_string())
        .filter(|branch| !branch.is_empty())
        .collect())
}

fn resolve_config_path(config_arg: Option<&str>, base_dir: &std::path::Path) -> std::path::PathBuf {
    match config_arg {
        Some(path) => {
            let p = std::path::PathBuf::from(path);
            if p.is_absolute() {
                p
            } else {
                base_dir.join(p)
            }
        }
        None => base_dir.join("config.json"),
    }
}

fn get_manifest(
    gui_enabled: bool,
    ticket_statuses: &[String],
    lead_statuses: &[String],
    branches: &[crm_app::crm::gui_fetcher::BranchOption],
) -> AppManifest {
    let mut arguments = vec![
        AppArg::new("--report", ArgType::MultiList)
            .default_value("tickets")
            .options(vec![
                "all",
                "tickets",
                "calls",
                "leads",
                "users",
                "incomplete_reservation",
                "none",
            ]),
        AppArg::new("--config", ArgType::String),
        AppArg::new("--start-date", ArgType::DateVar),
        AppArg::new("--end-date", ArgType::DateVar),
        AppArg::new("--custom-download-folder", ArgType::String),
    ];

    if gui_enabled {
        if !ticket_statuses.is_empty() {
            arguments.push(
                AppArg::new("--ticket-status", ArgType::MultiList)
                    .options(ticket_statuses.iter().cloned())
                    .depends_on(std::collections::HashMap::from([(
                        "--report".to_string(),
                        vec!["tickets".to_string(), "all".to_string()],
                    )])),
            );
        }
        if !lead_statuses.is_empty() {
            arguments.push(
                AppArg::new("--lead-status", ArgType::MultiList)
                    .options(lead_statuses.iter().cloned())
                    .depends_on(std::collections::HashMap::from([(
                        "--report".to_string(),
                        vec!["leads".to_string(), "all".to_string()],
                    )])),
            );
        }
        if !branches.is_empty() {
            arguments.push(
                AppArg::new("--branch", ArgType::MultiList)
                    .options(branches.iter().map(|branch| branch.name.clone()))
                    .depends_on(std::collections::HashMap::from([(
                        "--report".to_string(),
                        vec![
                            "tickets".to_string(),
                            "leads".to_string(),
                            "all".to_string(),
                        ],
                    )])),
            );
        }
    }

    AppManifest {
        plugin_api_version: Some(crm_tool::manifest::PROCESS_PLUGIN_API_VERSION),
        name: "CRM One-Shot Fetcher".to_string(),
        description: "Fetches CRM data on a one-off basis.".to_string(),
        arguments,
    }
}

async fn build_manifest(config_arg: Option<&str>) -> Result<AppManifest> {
    let exe_dir = executable_dir()?;
    let config_path = resolve_config_path(config_arg, &exe_dir);
    let config_path_str = config_path.to_string_lossy();
    let mut config = crm_app::crm::config::AppConfig::load(&config_path_str)
        .context("Failed to load CRM configuration for manifest")?;
    config
        .validate()
        .context("CRM configuration validation failed")?;

    if !config.gui {
        return Ok(get_manifest(false, &[], &[], &[]));
    }

    let mut builder = reqwest::Client::builder();
    if config.no_verify_ssl {
        builder = builder.danger_accept_invalid_certs(true);
    }
    let client = builder.build().context("Failed to build CRM HTTP client")?;
    crm_app::crm::auth::ensure_authenticated(&mut config, &client, false)
        .await
        .context("CRM authentication failed while loading status options")?;
    config.save(&config_path_str)?;

    let config = std::sync::Arc::new(tokio::sync::Mutex::new(config));
    let statuses = crm_app::crm::gui_fetcher::load_status_options(config.clone(), &client)
        .await
        .context("Failed to load active CRM status options")?;
    let branches = crm_app::crm::gui_fetcher::load_branch_options(config, &client)
        .await
        .context("Failed to load active CRM branches")?;
    let ticket_statuses = statuses
        .get("tickets")
        .into_iter()
        .flatten()
        .map(|status| status.name.clone())
        .collect::<Vec<_>>();
    let lead_statuses = statuses
        .get("leads")
        .into_iter()
        .flatten()
        .map(|status| status.name.clone())
        .collect::<Vec<_>>();

    if ticket_statuses.is_empty() && lead_statuses.is_empty() {
        anyhow::bail!("CRM status dropdown did not return active Ticket or Lead statuses");
    }

    Ok(get_manifest(
        true,
        &ticket_statuses,
        &lead_statuses,
        &branches,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn test_resolve_config_path_none() {
        let expected = executable_dir().unwrap().join("config.json");
        assert_eq!(
            resolve_config_path(None, &executable_dir().unwrap()),
            expected
        );
    }

    #[test]
    fn test_resolve_config_path_some_relative() {
        let relative_path = "custom_config.json";
        let expected = executable_dir().unwrap().join(relative_path);
        assert_eq!(
            resolve_config_path(Some(relative_path), &executable_dir().unwrap()),
            expected
        );
    }

    #[test]
    fn test_resolve_config_path_some_absolute() {
        // Use an OS-appropriate absolute path
        let absolute_path = if cfg!(windows) {
            "C:\\foo\\bar\\config.json"
        } else {
            "/foo/bar/config.json"
        };

        let expected = PathBuf::from(absolute_path);
        assert_eq!(
            resolve_config_path(Some(absolute_path), &executable_dir().unwrap()),
            expected
        );
    }
}

#[cfg(test)]
mod manifest_status_tests {
    use super::*;

    #[test]
    fn gui_manifest_exposes_status_options_only_for_selected_reports() {
        let manifest = get_manifest(
            true,
            &["open".to_string(), "closed".to_string()],
            &["new".to_string(), "follow-up".to_string()],
            &[],
        );
        let ticket = manifest
            .arguments
            .iter()
            .find(|arg| arg.name == "--ticket-status")
            .unwrap();
        assert_eq!(ticket.arg_type, ArgType::MultiList);
        assert_eq!(
            ticket.options.as_ref().unwrap(),
            &vec!["open".to_string(), "closed".to_string()]
        );
        assert_eq!(
            ticket.depends_on.as_ref().unwrap().get("--report").unwrap(),
            &vec!["tickets".to_string(), "all".to_string()]
        );
        let lead = manifest
            .arguments
            .iter()
            .find(|arg| arg.name == "--lead-status")
            .unwrap();
        assert_eq!(
            lead.options.as_ref().unwrap(),
            &vec!["new".to_string(), "follow-up".to_string()]
        );
        assert_eq!(
            lead.depends_on.as_ref().unwrap().get("--report").unwrap(),
            &vec!["leads".to_string(), "all".to_string()]
        );
    }

    #[test]
    fn gui_manifest_exposes_branch_names_as_optional_multi_select() {
        let branches = vec![
            crm_app::crm::gui_fetcher::BranchOption {
                id: "branch-id-1".to_string(),
                name: "DSFMC-Nuzha".to_string(),
                code: "nzh".to_string(),
            },
            crm_app::crm::gui_fetcher::BranchOption {
                id: "branch-id-2".to_string(),
                name: "DSFMC-Basateen".to_string(),
                code: "bst".to_string(),
            },
        ];
        let manifest = get_manifest(true, &[], &[], &branches);
        let branch = manifest
            .arguments
            .iter()
            .find(|arg| arg.name == "--branch")
            .unwrap();
        assert_eq!(branch.arg_type, ArgType::MultiList);
        assert_eq!(
            branch.options.as_ref().unwrap(),
            &vec!["DSFMC-Nuzha".to_string(), "DSFMC-Basateen".to_string()]
        );
        assert_eq!(
            branch.depends_on.as_ref().unwrap().get("--report").unwrap(),
            &vec![
                "tickets".to_string(),
                "leads".to_string(),
                "all".to_string()
            ]
        );
    }

    #[test]
    fn branch_cli_accepts_json_arrays_without_delimiter_ambiguity_and_legacy_values() {
        assert_eq!(
            parse_branch_selection(Some(r#"["North","East, Main"]"#)).unwrap(),
            vec!["North", "East, Main"]
        );
        assert_eq!(
            parse_branch_selection(Some("DSFMC-Nuzha")).unwrap(),
            vec!["DSFMC-Nuzha"]
        );
        assert_eq!(
            parse_branch_selection(Some("North,South")).unwrap(),
            vec!["North", "South"]
        );
        assert!(parse_branch_selection(Some("[")).is_err());
        assert!(parse_branch_selection(None).unwrap().is_empty());
    }

    #[test]
    fn non_gui_manifest_does_not_expose_status_arguments() {
        let manifest = get_manifest(false, &[], &[], &[]);
        assert!(!manifest
            .arguments
            .iter()
            .any(|arg| { arg.name == "--ticket-status" || arg.name == "--lead-status" }));
    }

    #[test]
    fn status_cli_arguments_accept_comma_delimited_selections() {
        let options = CrmCliOptions::try_parse_from([
            "crm",
            "--ticket-status",
            "open,closed",
            "--lead-status",
            "new",
            "--branch",
            "DSFMC-Nuzha,DSFMC-Basateen",
        ])
        .unwrap();
        assert_eq!(options.ticket_status, vec!["open", "closed"]);
        assert_eq!(options.lead_status, vec!["new"]);
        assert_eq!(
            parse_branch_selection(options.branch.as_deref()).unwrap(),
            vec!["DSFMC-Nuzha", "DSFMC-Basateen"]
        );
    }
}

#[cfg(test)]
mod process_mode_tests {
    use super::*;

    #[test]
    fn hidden_process_request_flag_is_accepted_without_changing_report_cli() {
        let options = CrmCliOptions::try_parse_from(["crm", "--process-request"]).unwrap();
        assert!(options.process_request);
        assert_eq!(options.report, vec!["tickets"]);
    }

    #[test]
    fn process_request_flag_accepts_existing_config_path_option() {
        let options =
            CrmCliOptions::try_parse_from(["crm", "--process-request", "--config", "crm.json"])
                .unwrap();
        assert!(options.process_request);
        assert_eq!(options.config.as_deref(), Some("crm.json"));
    }
}
