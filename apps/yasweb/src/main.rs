use anyhow::{Context, Result};
use crm_tool::manifest::{AppArg, AppManifest, ArgType};
use jiff::ZonedDateTime;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use clap::Parser;
use crm_tool::utils::{
    executable_dir, intercept_manifest, parse_log_level, setup_logging_with_levels, InterceptResult,
};
use tokio::fs;
use tracing::{error, info};
use yasweb_app::yasweb::api::{write_report_export, ApiClient};
use yasweb_app::yasweb::browser::run_browser_tab;
use yasweb_app::yasweb::config::{
    resolve_report_filters, DiscoveredReportFilters, FilterSettings, ReportConfig, YaswebConfig,
};

static YASWEB_RUN_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Parser)]
#[command(name = "yasweb", about = "YAS Web Scraper", version)]
pub struct YaswebCliOptions {
    #[arg(long, value_delimiter = ',')]
    name: Vec<String>,
    #[arg(long)]
    r#type: Option<String>,
    #[arg(long, default_value = "yasweb_config.json")]
    config: String,
    #[arg(long)]
    filters: Option<String>,
    #[arg(long)]
    start_date: Option<String>,
    #[arg(long)]
    end_date: Option<String>,
    #[arg(long, hide = true, action = clap::ArgAction::SetTrue)]
    monthly: bool,
    #[arg(long, action = clap::ArgAction::SetTrue)]
    add_time_to_file: bool,
    #[arg(long)]
    download_path: Option<String>,
    #[arg(long, hide = true)]
    manifest: bool,
    #[arg(long, hide = true, action = clap::ArgAction::SetTrue)]
    diagnostics: bool,
}

fn validate_report_date_range(
    report_name: &str,
    report_conf: Option<&ReportConfig>,
    start_date: Option<&str>,
    end_date: Option<&str>,
) -> Result<()> {
    let Some(report_conf) = report_conf else {
        return Ok(());
    };
    if report_conf.start_date_key.is_none() && report_conf.end_date_key.is_none() {
        return Ok(());
    }
    if let Some(date_key) = report_conf.start_date_key.as_ref() {
        let mandatory = report_conf
            .filter_settings
            .get(&date_key.key)
            .and_then(|settings| settings.mandatory)
            .unwrap_or(false);
        let value = start_date.map(str::trim).filter(|value| !value.is_empty());
        if mandatory && value.is_none() {
            anyhow::bail!(
                "Report '{}' cannot start: mandatory filter '{}' requires a value or Default.",
                report_name,
                date_key.key
            );
        }
        if let Some(value) = value {
            if crm_tool::utils::parse_flexible_date(value).is_none() {
                anyhow::bail!(
                    "Invalid date '{}' for mandatory Yasweb filter '{}' in report '{}'.",
                    value,
                    date_key.key,
                    report_name
                );
            }
        }
    }
    if let Some(date_key) = report_conf.end_date_key.as_ref() {
        let mandatory = report_conf
            .filter_settings
            .get(&date_key.key)
            .and_then(|settings| settings.mandatory)
            .unwrap_or(true);
        let value = end_date.map(str::trim).filter(|value| !value.is_empty());
        if mandatory && value.is_none() {
            anyhow::bail!(
                "Report '{}' cannot start: mandatory filter '{}' requires a value or Default.",
                report_name,
                date_key.key
            );
        }
        if let Some(value) = value {
            if crm_tool::utils::parse_flexible_date(value).is_none() {
                anyhow::bail!(
                    "Invalid date '{}' for mandatory Yasweb filter '{}' in report '{}'.",
                    value,
                    date_key.key,
                    report_name
                );
            }
        }
    }
    Ok(())
}

fn get_manifest(config_path: Option<PathBuf>) -> AppManifest {
    let mut report_names = Vec::new();
    let mut filter_dependencies: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();
    let mut type_autofills: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    let mut filter_autofills: std::collections::HashMap<
        String,
        std::collections::HashMap<String, String>,
    > = std::collections::HashMap::new();
    // Merge known options for shared filters; reports without cached options must
    // not erase dropdown choices discovered from another report.
    let mut filter_options: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();

    if let Some(path) = config_path.clone() {
        if let Ok(config_str) = std::fs::read_to_string(&path) {
            if let Ok(config) = serde_json::from_str::<YaswebConfig>(&config_str) {
                let mut ordered_names = config
                    .report_order
                    .iter()
                    .filter(|name| config.reports.contains_key(*name))
                    .cloned()
                    .collect::<Vec<_>>();
                let mut legacy_names = config
                    .reports
                    .keys()
                    .filter(|name| !ordered_names.contains(name))
                    .cloned()
                    .collect::<Vec<_>>();
                legacy_names.sort();
                ordered_names.extend(legacy_names);

                for name in ordered_names {
                    let Some(report) = config.reports.get(&name) else {
                        continue;
                    };
                    report_names.push(name.clone());

                    if !report.report_type.trim().is_empty() {
                        type_autofills.insert(name.clone(), report.report_type.clone());
                    }

                    let start_key = report
                        .start_date_key
                        .clone()
                        .map(|k| k.key)
                        .unwrap_or_default();
                    let end_key = report
                        .end_date_key
                        .clone()
                        .map(|k| k.key)
                        .unwrap_or_default();

                    for (filter_key, filter_val) in &report.filters {
                        // Skip generating filter args for standard date keys since we map --start-date/--end-date to them
                        if filter_key == &start_key || filter_key == &end_key {
                            continue;
                        }

                        let options = report
                            .filter_options
                            .get(filter_key)
                            .map(|values| {
                                values
                                    .iter()
                                    .filter(|value| !value.trim().is_empty())
                                    .cloned()
                                    .collect::<Vec<_>>()
                            })
                            .filter(|values| !values.is_empty());
                        if let Some(options) = options {
                            let cached = filter_options.entry(filter_key.clone()).or_default();
                            for option in options {
                                if !cached.contains(&option) {
                                    cached.push(option);
                                }
                            }
                        }

                        filter_dependencies
                            .entry(filter_key.clone())
                            .or_default()
                            .push(name.clone());

                        let default_value = report
                            .filter_settings
                            .get(filter_key)
                            .and_then(|settings| settings.default.as_deref())
                            .filter(|value| !value.trim().is_empty());
                        let autofill_value = if filter_val.trim().is_empty() {
                            default_value
                        } else {
                            Some(filter_val.as_str())
                        };
                        if let Some(value) = autofill_value {
                            filter_autofills
                                .entry(filter_key.clone())
                                .or_default()
                                .insert(name.clone(), value.to_string());
                        }
                    }
                }
            }
        }
    }

    for options in filter_options.values_mut() {
        options.sort();
        options.dedup();
    }
    for dependencies in filter_dependencies.values_mut() {
        dependencies.sort();
        dependencies.dedup();
    }

    let arg_name = AppArg::new(
        "--name",
        if report_names.is_empty() {
            ArgType::String
        } else {
            ArgType::MultiList
        },
    )
    .required(true)
    .depends_on(std::collections::HashMap::from([(
        "--type".to_string(),
        vec!["Standard Report".to_string(), "Report Manager".to_string()],
    )]));
    let arg_name = if report_names.is_empty() {
        arg_name
    } else {
        arg_name.options(report_names)
    };

    let mut type_map = std::collections::HashMap::new();
    if !type_autofills.is_empty() {
        type_map.insert("--name".to_string(), type_autofills);
    }

    let mut arg_type = AppArg::new("--type", ArgType::List)
        .required(true)
        .options(vec![
            "Standard Report".to_string(),
            "Report Manager".to_string(),
        ]);
    if !type_map.is_empty() {
        arg_type = arg_type.autofill(type_map);
    }

    let mut arguments = vec![
        AppArg::new("--config", ArgType::String),
        arg_type,
        arg_name,
        AppArg::new("--start-date", ArgType::DateVar),
        AppArg::new("--end-date", ArgType::DateVar),
        AppArg::new("--add-time-to-file", ArgType::Boolean),
        AppArg::new("--download-path", ArgType::String),
    ];

    let mut sorted_filters: Vec<_> = filter_dependencies.into_iter().collect();
    sorted_filters.sort_by(|a, b| a.0.cmp(&b.0));
    for (f_name, deps) in sorted_filters {
        let mut depends_map = std::collections::HashMap::new();
        depends_map.insert("--name".to_string(), deps);

        let autofill_opt = if let Some(fills) = filter_autofills.get(&f_name) {
            let mut map = std::collections::HashMap::new();
            map.insert("--name".to_string(), fills.clone());
            Some(map)
        } else {
            None
        };

        let options = filter_options.remove(&f_name).unwrap_or_default();
        let arg_type = if options.is_empty() {
            ArgType::String
        } else {
            ArgType::List
        };
        let mut arg = AppArg::new(format!("--filter-{}", f_name), arg_type).depends_on(depends_map);
        if !options.is_empty() {
            arg = arg.options(options);
        }
        if let Some(auto) = autofill_opt {
            arg = arg.autofill(auto);
        }
        arguments.push(arg);
    }

    AppManifest {
        plugin_api_version: Some(crm_tool::manifest::PROCESS_PLUGIN_API_VERSION),
        name: "Yasweb Report Execution Engine".to_string(),
        description: "Executes configured Yasweb/MIS reports through browser automation or the direct MIS API.".to_string(),
        arguments,
    }
}

fn normalize_filter_cli_args(args: Vec<String>) -> Result<Vec<String>> {
    let mut normalized = Vec::with_capacity(args.len());
    let mut filters = HashMap::new();
    let mut has_filters = false;
    let mut args = args.into_iter();

    if let Some(program) = args.next() {
        normalized.push(program);
    }

    while let Some(argument) = args.next() {
        if argument == "--filters" {
            let value = args
                .next()
                .context("--filters requires a JSON object value")?;
            let parsed: HashMap<String, String> =
                serde_json::from_str(&value).context("Failed to parse filters JSON")?;
            filters.extend(parsed);
            has_filters = true;
        } else if let Some(value) = argument.strip_prefix("--filters=") {
            let parsed: HashMap<String, String> =
                serde_json::from_str(value).context("Failed to parse filters JSON")?;
            filters.extend(parsed);
            has_filters = true;
        } else if let Some(filter_key) = argument.strip_prefix("--filter-") {
            let (filter_key, value) = if let Some((key, value)) = filter_key.split_once('=') {
                (key, value.to_string())
            } else {
                let value = args
                    .next()
                    .with_context(|| format!("{} requires a value", argument))?;
                (filter_key, value)
            };

            if filter_key.trim().is_empty() {
                anyhow::bail!("Filter argument name cannot be empty");
            }
            filters.insert(filter_key.to_string(), value);
            has_filters = true;
        } else {
            normalized.push(argument);
        }
    }

    if has_filters {
        normalized.push("--filters".to_string());
        normalized
            .push(serde_json::to_string(&filters).context("Failed to serialize filter arguments")?);
    }

    Ok(normalized)
}

fn parse_cli_options(args: Vec<String>) -> Result<Option<YaswebCliOptions>> {
    let args = normalize_filter_cli_args(args)?;
    match YaswebCliOptions::try_parse_from(args) {
        Ok(options) => Ok(Some(options)),
        Err(error)
            if matches!(
                error.kind(),
                clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion
            ) =>
        {
            error.print()?;
            Ok(None)
        }
        Err(error) => Err(error.into()),
    }
}

fn normalize_filter_key(value: &str) -> String {
    value
        .replace('_', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn sanitize_filename_component(value: &str) -> String {
    let mut sanitized = String::with_capacity(value.len());
    for ch in value.chars() {
        if ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
            sanitized.push('_');
        } else {
            sanitized.push(ch);
        }
    }

    if sanitized.chars().all(|ch| ch == '.' || ch == ' ') {
        return "report".to_string();
    }
    let sanitized = sanitized.replace("..", "_");
    let sanitized = sanitized.trim().trim_matches('.').trim_end_matches(' ');
    if sanitized.is_empty() {
        "report".to_string()
    } else {
        sanitized.to_string()
    }
}

struct TempDownloadDirGuard(PathBuf);

impl TempDownloadDirGuard {
    fn new(path: PathBuf) -> Self {
        Self(path)
    }
}

impl Drop for TempDownloadDirGuard {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            if error.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(
                    "Failed to clean invocation-owned Yasweb temporary directory {:?}: {}",
                    self.0,
                    error
                );
            }
        }
    }
}

fn create_yasweb_run_id() -> Result<String> {
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .context("System clock is before UNIX_EPOCH while creating a Yasweb run id")?
        .as_nanos();
    let sequence = YASWEB_RUN_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    Ok(format!("{}_{}_{}", std::process::id(), timestamp, sequence))
}

fn report_profile_dir(
    executable_dir: &Path,
    report_name: &str,
    date_suffix: &str,
    report_index: usize,
    run_id: &str,
) -> PathBuf {
    executable_dir.join("yasweb_chrome_data").join(format!(
        "session_{}_{}_{}_{}",
        sanitize_filename_component(report_name),
        sanitize_filename_component(date_suffix),
        report_index,
        run_id
    ))
}

fn create_operation_limit(concurrency: usize) -> Option<Arc<tokio::sync::Semaphore>> {
    (concurrency > 0).then(|| Arc::new(tokio::sync::Semaphore::new(concurrency)))
}

fn config_lock_path(config_path: &Path) -> PathBuf {
    let mut lock_path = config_path.as_os_str().to_os_string();
    lock_path.push(".lock");
    PathBuf::from(lock_path)
}

fn persist_discovered_report(
    config_path: &Path,
    report_name: &str,
    report_type: &str,
    discovered_filters: DiscoveredReportFilters,
) -> Result<()> {
    let lock_path = config_lock_path(config_path);
    let config_lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .with_context(|| format!("Failed to open Yasweb config lock {:?}", lock_path))?;
    fs2::FileExt::lock_exclusive(&config_lock)
        .with_context(|| format!("Failed to lock Yasweb config {:?}", config_path))?;

    let latest_config_content = std::fs::read_to_string(config_path).with_context(|| {
        format!(
            "Failed to read Yasweb config at {:?} before updating filters",
            config_path
        )
    })?;
    let mut latest_config: YaswebConfig = serde_json::from_str(&latest_config_content)
        .with_context(|| {
            format!(
                "Refusing to overwrite invalid Yasweb config at {:?}",
                config_path
            )
        })?;

    let mut updated_filters = false;
    if !latest_config.reports.contains_key(report_name) {
        if report_type.trim().is_empty() {
            anyhow::bail!(
                "Cannot register new Yasweb report '{}' without its report type.",
                report_name
            );
        }
        latest_config.reports.insert(
            report_name.to_string(),
            ReportConfig {
                report_type: report_type.to_string(),
                filters: HashMap::new(),
                filter_options: HashMap::new(),
                filter_settings: HashMap::new(),
                start_date_key: None,
                end_date_key: None,
                download_path: None,
            },
        );
        if !latest_config
            .report_order
            .iter()
            .any(|name| name == report_name)
        {
            latest_config.report_order.push(report_name.to_string());
        }
        updated_filters = true;
    } else if !latest_config
        .report_order
        .iter()
        .any(|name| name == report_name)
    {
        let mut legacy_names = latest_config.reports.keys().cloned().collect::<Vec<_>>();
        legacy_names.sort();
        latest_config.report_order = legacy_names;
        updated_filters = true;
    }
    let report = latest_config
        .reports
        .get_mut(report_name)
        .expect("report was inserted or already existed");
    for filter in discovered_filters.names {
        let filter_key = report
            .filters
            .keys()
            .find(|existing| normalize_filter_key(existing) == normalize_filter_key(&filter))
            .cloned()
            .unwrap_or(filter);
        if let std::collections::hash_map::Entry::Vacant(entry) =
            report.filters.entry(filter_key.clone())
        {
            entry.insert(String::new());
            updated_filters = true;
        }
        if let std::collections::hash_map::Entry::Vacant(entry) =
            report.filter_settings.entry(filter_key)
        {
            entry.insert(FilterSettings::default());
            updated_filters = true;
        }
    }
    for (filter, options) in discovered_filters.options {
        let filter_key = report
            .filters
            .keys()
            .find(|existing| normalize_filter_key(existing) == normalize_filter_key(&filter))
            .cloned()
            .unwrap_or(filter);
        let cached = report.filter_options.entry(filter_key).or_default();
        for option in options {
            if !option.trim().is_empty() && !cached.contains(&option) {
                cached.push(option);
                updated_filters = true;
            }
        }
    }

    if updated_filters {
        info!(
            "Updating yasweb_config.json with discovered report/filter metadata for {}...",
            report_name
        );
        let serialized = serde_json::to_string_pretty(&latest_config)
            .context("Failed to serialize Yasweb config after discovering filters")?;
        crm_tool::utils::atomic_write(config_path, &serialized)
            .context("Failed to persist discovered Yasweb filters")?;
    }

    Ok(())
}

fn available_output_path(requested: &std::path::Path) -> std::path::PathBuf {
    if !requested.exists() {
        return requested.to_path_buf();
    }

    let parent = requested
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."));
    let stem = requested
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("report");
    let extension = requested
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("xlsx");
    for suffix in 1u32.. {
        let candidate = parent.join(format!("{stem} ({suffix}).{extension}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    unreachable!("u32 output suffix space exhausted")
}

pub fn finalize_download(
    temp_dl_dir: &std::path::Path,
    final_out_dir: &std::path::Path,
    final_filename: &str,
) -> anyhow::Result<()> {
    let final_filename = sanitize_filename_component(final_filename);
    if !temp_dl_dir.is_dir() {
        anyhow::bail!("Download directory does not exist: {:?}", temp_dl_dir);
    }

    std::fs::create_dir_all(final_out_dir)
        .with_context(|| format!("Failed to create download directory {:?}", final_out_dir))?;

    // Keep the stable cross-process lock outside the report directory. Never unlink it.
    use std::hash::{Hash, Hasher};
    let canonical_out_dir = final_out_dir.canonicalize().with_context(|| {
        format!(
            "Failed to canonicalize output directory {:?}",
            final_out_dir
        )
    })?;
    let mut path_hasher = std::collections::hash_map::DefaultHasher::new();
    canonical_out_dir.hash(&mut path_hasher);
    let lock_path = std::env::temp_dir().join(format!(
        "crm-yasweb-finalize-{:016x}.lock",
        path_hasher.finish()
    ));
    let output_lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .with_context(|| format!("Failed to open output lock {:?}", lock_path))?;
    fs2::FileExt::lock_exclusive(&output_lock)
        .with_context(|| format!("Failed to lock output directory {:?}", final_out_dir))?;

    let entries = std::fs::read_dir(temp_dl_dir)
        .with_context(|| format!("Failed to read download directory {:?}", temp_dl_dir))?;
    let mut report_files = Vec::new();
    for entry in entries {
        let entry = entry.with_context(|| format!("Failed to read entry in {:?}", temp_dl_dir))?;
        let path = entry.path();
        if path.is_file()
            && path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("xlsx")
                        || ext.eq_ignore_ascii_case("xls")
                        || ext.eq_ignore_ascii_case("csv")
                })
        {
            report_files.push(path);
        }
    }

    if report_files.is_empty() {
        anyhow::bail!(
            "No completed XLSX, XLS, or CSV report was found in {:?}",
            temp_dl_dir
        );
    }

    for path in &report_files {
        let ext = path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("xlsx");
        let mut final_name = final_filename.to_string();
        if !ext.eq_ignore_ascii_case("xlsx") {
            final_name = final_name.replace(".xlsx", &format!(".{}", ext));
        }
        let requested_out_file = final_out_dir.join(final_name);
        let out_file = available_output_path(&requested_out_file);

        tracing::info!("Moving downloaded file from {:?} to {:?}", path, out_file);
        if let Err(rename_error) = std::fs::rename(path, &out_file) {
            tracing::warn!(
                "Rename/move failed for {:?} -> {:?}: {}; falling back to copy",
                path,
                out_file,
                rename_error
            );
            if let Err(copy_error) = std::fs::copy(path, &out_file) {
                let _ = std::fs::remove_file(&out_file);
                return Err(copy_error).with_context(|| {
                    format!("Failed to move or copy report {:?} to {:?}", path, out_file)
                });
            }

            let source_len = std::fs::metadata(path)
                .with_context(|| format!("Failed to inspect source report {:?}", path))?
                .len();
            let destination_len = std::fs::metadata(&out_file)
                .with_context(|| format!("Failed to inspect copied report {:?}", out_file))?
                .len();
            if source_len != destination_len {
                let _ = std::fs::remove_file(&out_file);
                anyhow::bail!(
                    "Copied report size mismatch for {:?} -> {:?}",
                    path,
                    out_file
                );
            }

            std::fs::remove_file(path)
                .with_context(|| format!("Copied report but could not remove source {:?}", path))?;
        }
    }

    // Only remove the temporary directory after every report file has been moved successfully.
    std::fs::remove_dir_all(temp_dl_dir).with_context(|| {
        format!(
            "Reports moved, but failed to clean temporary directory {:?}",
            temp_dl_dir
        )
    })?;
    Ok(())
}
/// Runs the YAS Web scraper command-line application.
///
/// # Errors
///
/// Returns an error when the executable directory, configuration, logging setup,
/// filter input, configuration persistence, or report execution cannot be prepared
/// successfully.
///
/// # Examples
///
/// ```
/// # fn main() {
/// let args = ["yasweb", "--name", "sales"];
/// assert_eq!(args[1], "--name");
/// # }
/// ```
#[tokio::main]
async fn main() -> Result<()> {
    let result = main_inner().await;
    if let Err(error) = &result {
        tracing::error!(error = %format!("{error:#}"), "YASWEB application terminated with an error");
        eprintln!("YASWEB application terminated with an error: {error:#}");
    }
    result
}

async fn main_inner() -> Result<()> {
    if crm_tool::utils::print_build_info_if_requested("yasweb") {
        return Ok(());
    }
    // Pre-parse args to look for --manifest and try to parse --config manually first
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|arg| arg == "--manifest") {
        let mut config_path_opt = None;
        for i in 0..args.len() {
            if args[i] == "--config" && i + 1 < args.len() {
                config_path_opt = Some(PathBuf::from(&args[i + 1]));
                break;
            }
        }

        let exe_dir = executable_dir()?;
        let config_path = config_path_opt.unwrap_or_else(|| exe_dir.join("yasweb_config.json"));
        if let InterceptResult::ExitSuccessfully =
            intercept_manifest(get_manifest(Some(config_path)))
        {
            return Ok(());
        }
    }

    let Some(options) = parse_cli_options(args)? else {
        return Ok(());
    };
    let diagnostics_mode = options.diagnostics;
    // Accepted for compatibility with stored arguments; Runner owns date-range scheduling.
    let _legacy_monthly = options.monthly;

    let p = PathBuf::from(options.config);
    let exe_dir = executable_dir()?;
    let config_path = if p.is_absolute() { p } else { exe_dir.join(p) };

    let mut config: YaswebConfig =
        crm_tool::utils::load_or_create_config(&config_path, &YaswebConfig::default())?;

    config
        .validate()
        .context("Configuration validation failed")?;

    let stdout_log_level = if diagnostics_mode {
        parse_log_level("TRACE")?
    } else {
        parse_log_level(&config.log_stdout_level)?
    };
    let file_log_level = if diagnostics_mode {
        parse_log_level("TRACE")?
    } else {
        parse_log_level(&config.log_file_level)?
    };
    let _guard = setup_logging_with_levels("yasweb", stdout_log_level, file_log_level)?;
    if diagnostics_mode {
        info!("YASWEB MAXIMUM DIAGNOSTICS MODE enabled: file and console logging set to TRACE");
    }
    match yasweb_app::yasweb::diagnostics::install_diagnostics_script() {
        Ok(path) => info!(
            "YASWEB PowerShell diagnostics utility available at {:?}",
            path
        ),
        Err(error) => tracing::warn!(
            "Could not install optional Yasweb PowerShell diagnostics utility: {:#}",
            error
        ),
    }
    if !config.api {
        let save_html_diagnostics = config.save_html_diagnostics || diagnostics_mode;
        yasweb_app::yasweb::browser::debug::set_html_diagnostics_enabled(save_html_diagnostics);
        info!(
            "YASWEB authenticated HTML diagnostics persistence: {}",
            save_html_diagnostics
        );
    }

    let config_updated = config.finalize_runtime_fields();

    let active_report_names = options.name;
    let active_report_type_global = options.r#type.unwrap_or_default();

    let mut active_filters_global: HashMap<String, String> = HashMap::new();
    if let Some(filters_str) = options.filters {
        if !filters_str.trim().is_empty() {
            active_filters_global =
                serde_json::from_str(&filters_str).context("Failed to parse filters JSON")?;
        }
    }

    let start_date_str_global = options.start_date;
    let end_date_str_global = options.end_date;
    let add_time_to_file = options.add_time_to_file;
    let cli_download_path = options.download_path;

    if active_report_names.is_empty() {
        error!("Validation failed: --name is required.");
        anyhow::bail!("Validation failed: --name is required.");
    }

    use crm_tool::utils::replace_date_vars;

    let start_date_str_global = start_date_str_global.map(|s| replace_date_vars(&s, None));
    let end_date_str_global =
        end_date_str_global.map(|e| replace_date_vars(&e, start_date_str_global.as_deref()));

    let mut new_filters_global = HashMap::new();
    for (k, v) in active_filters_global.into_iter() {
        let base = start_date_str_global.as_deref();
        new_filters_global.insert(k, replace_date_vars(&v, base));
    }
    active_filters_global = new_filters_global;

    let _config_path_clone = config_path.clone();

    // 1. First, sequentially update config for all reports if CLI params were provided
    let mut config_updated_global = config_updated;
    for active_report_name in &active_report_names {
        if !active_report_type_global.is_empty() || !active_filters_global.is_empty() {
            let (
                existing_report_type,
                mut existing_filters,
                existing_start_key,
                existing_end_key,
                existing_download_path,
                existing_filter_options,
                mut existing_filter_settings,
            ) = if let Some(existing) = config.reports.get(active_report_name) {
                (
                    existing.report_type.clone(),
                    existing.filters.clone(),
                    existing.start_date_key.clone(),
                    existing.end_date_key.clone(),
                    existing.download_path.clone(),
                    existing.filter_options.clone(),
                    existing.filter_settings.clone(),
                )
            } else {
                (
                    String::new(),
                    HashMap::new(),
                    None,
                    None,
                    None,
                    HashMap::new(),
                    HashMap::new(),
                )
            };
            existing_filters.extend(active_filters_global.clone());
            for filter_key in existing_filters.keys() {
                existing_filter_settings
                    .entry(filter_key.clone())
                    .or_insert_with(FilterSettings::default);
            }

            let report_conf = ReportConfig {
                report_type: if active_report_type_global.is_empty() {
                    existing_report_type
                } else {
                    active_report_type_global.clone()
                },
                filters: existing_filters,
                filter_options: existing_filter_options,
                filter_settings: existing_filter_settings,
                start_date_key: existing_start_key,
                end_date_key: existing_end_key,
                download_path: existing_download_path,
            };
            config
                .reports
                .insert(active_report_name.clone(), report_conf);
            config_updated_global = true;
        }
    }

    if config_updated_global {
        info!("Updating yasweb_config.json with CLI report parameters...");
        let path = config_path.clone();
        let report_names = active_report_names.clone();
        let report_type = active_report_type_global.clone();
        let filters = active_filters_global.clone();
        let runtime_reports = config.reports.clone();
        let finalize_date_formats = config_updated;
        tokio::task::spawn_blocking(move || -> Result<()> {
            let lock_path = config_lock_path(&path);
            let config_lock = std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(&lock_path)
                .with_context(|| format!("Failed to open Yasweb config lock {:?}", lock_path))?;
            fs2::FileExt::lock_exclusive(&config_lock)
                .with_context(|| format!("Failed to lock Yasweb config {:?}", path))?;
            let latest_content = std::fs::read_to_string(&path)
                .with_context(|| format!("Failed to read Yasweb config {:?}", path))?;
            let mut latest: YaswebConfig =
                serde_json::from_str(&latest_content).with_context(|| {
                    format!("Refusing to overwrite invalid Yasweb config {:?}", path)
                })?;
            for report_name in report_names {
                if !report_type.is_empty() || !filters.is_empty() {
                    if let Some(existing) = latest.reports.get_mut(&report_name) {
                        if !report_type.is_empty() {
                            existing.report_type = report_type.clone();
                        }
                        if !filters.is_empty() {
                            existing.filters.extend(filters.clone());
                        }
                    } else if let Some(mut report) = runtime_reports.get(&report_name).cloned() {
                        if !report_type.is_empty() {
                            report.report_type = report_type.clone();
                        }
                        if !filters.is_empty() {
                            report.filters.extend(filters.clone());
                        }
                        latest.reports.insert(report_name, report);
                    }
                }
            }

            // Persist only runtime-derived empty-format healing. Keep any newer
            // keys/options/global settings written by another process intact.
            for (name, runtime_report) in &runtime_reports {
                if let Some(latest_report) = latest.reports.get_mut(name) {
                    if finalize_date_formats {
                        if let (Some(current), Some(runtime)) = (
                            latest_report.start_date_key.as_mut(),
                            runtime_report.start_date_key.as_ref(),
                        ) {
                            if current.format.is_empty() {
                                current.format = runtime.format.clone();
                            }
                        }
                        if let (Some(current), Some(runtime)) = (
                            latest_report.end_date_key.as_mut(),
                            runtime_report.end_date_key.as_ref(),
                        ) {
                            if current.format.is_empty() {
                                current.format = runtime.format.clone();
                            }
                        }
                    }
                    for (filter_key, settings) in &runtime_report.filter_settings {
                        latest_report
                            .filter_settings
                            .entry(filter_key.clone())
                            .or_insert_with(|| settings.clone());
                    }
                }
            }
            let serialized = serde_json::to_string_pretty(&latest)
                .context("Failed to serialize updated Yasweb config")?;
            crm_tool::utils::atomic_write(&path, &serialized)
                .context("Failed to write updated yasweb_config.json")
        })
        .await
        .context("Failed to join blocking task")??;
        info!("yasweb_config.json updated successfully.");
    }

    info!("Loaded config: {:#?}", config);
    info!("Loaded config for URL: {}", config.url);

    let mut report_futures = Vec::new();
    // Inter-process file locks serialize config read-modify-write cycles.
    // A zero limit means unlimited operations; positive values share one semaphore across reports.
    let operation_limit = create_operation_limit(config.concurrency);
    if config.concurrency == 0 {
        info!("YASWEB operation concurrency limit: unlimited");
    } else {
        info!("YASWEB operation concurrency limit: {}", config.concurrency);
    }

    // Resolve and validate every selected report before API authentication or Chrome startup.
    let mut resolved_filters_by_report = HashMap::new();
    for report_name in &active_report_names {
        let report = config.reports.get(report_name).ok_or_else(|| {
            anyhow::anyhow!(
                "Report '{}' is not configured. Select a report with an existing configuration.",
                report_name
            )
        })?;
        let resolved = resolve_report_filters(report_name, report, &active_filters_global)?;
        let resolved_start = report
            .start_date_key
            .as_ref()
            .and_then(|key| resolved.get(&key.key))
            .map(String::as_str);
        let resolved_end = report
            .end_date_key
            .as_ref()
            .and_then(|key| resolved.get(&key.key))
            .map(String::as_str);
        validate_report_date_range(
            report_name,
            Some(report),
            start_date_str_global
                .as_deref()
                .filter(|value| !value.trim().is_empty())
                .or(resolved_start),
            end_date_str_global
                .as_deref()
                .filter(|value| !value.trim().is_empty())
                .or(resolved_end),
        )?;
        resolved_filters_by_report.insert(report_name.clone(), resolved);
    }

    let api_client = if config.api {
        info!("YASWEB execution mode: direct MIS API (Chrome will not be launched)");
        Some(Arc::new(ApiClient::connect(&config).await?))
    } else {
        info!("YASWEB execution mode: existing browser/iframe automation");
        None
    };

    for active_report_name in active_report_names {
        let active_report_type = active_report_type_global.clone();
        let active_filters = resolved_filters_by_report
            .get(&active_report_name)
            .cloned()
            .unwrap_or_default();
        let start_date_str = start_date_str_global.clone();
        let end_date_str = end_date_str_global.clone();
        let cli_download_path = cli_download_path.clone();

        let config = config.clone();
        let config_path_clone = config_path.clone();
        let operation_limit = operation_limit.clone();
        let api_client = api_client.clone();

        let active_report_name_clone_for_future = active_report_name.clone();

        // Push an async block into our futures list
        report_futures.push(async move {
            let active_report_name = active_report_name_clone_for_future;
            // Every process/report invocation gets its own Chrome profile and download folder.
            let run_id = create_yasweb_run_id()?;
            info!("YASWEB RUN INSTANCE: report='{}' run_id={}", active_report_name, run_id);
            let mut active_report_type = active_report_type;
            let active_filters = active_filters;

            // Retrieve from config
            if let Some(cached) = config.reports.get(&active_report_name) {
                info!("Found cached configuration for '{}'", active_report_name);
                if active_report_type.is_empty() {
                    active_report_type = cached.report_type.clone();
                }

            } else {
                error!(
                    "Report '{}' not found in config and no --type/--filters provided via CLI.",
                    active_report_name
                );
                return Err(anyhow::anyhow!(
                    "Report '{}' not found in config and no --type/--filters provided via CLI.",
                    active_report_name
                ));
            }

            // Runner owns scheduling; YASWEB executes one requested date range per invocation.
            let date_ranges: Vec<(String, String)> = vec![(String::new(), String::new())];

            let config_clone = config.clone();
            let active_report_name_clone = active_report_name.clone();
            let cli_download_path_clone = cli_download_path.clone();

            // Runner supplies the requested date range. YASWEB runs one browser operation per invocation.
            let i = 0;
            let (start_dt, end_dt) = (&date_ranges[0].0, &date_ranges[0].1);
                let mut tasks = Vec::new();
                    let config_task = config.clone();
                    let active_report_name_task = active_report_name.clone();
                    let active_report_type_task = active_report_type.clone();

                    let mut run_filters = active_filters.clone();
                    let report_conf_opt = config.reports.get(&active_report_name);
                    let effective_start_date = start_date_str
                        .clone()
                        .filter(|value| !value.trim().is_empty())
                        .or_else(|| {
                        report_conf_opt
                            .and_then(|report| report.start_date_key.as_ref())
                            .and_then(|key| run_filters.get(&key.key).cloned())
                    });
                    let effective_end_date = end_date_str
                        .clone()
                        .filter(|value| !value.trim().is_empty())
                        .or_else(|| {
                        report_conf_opt
                            .and_then(|report| report.end_date_key.as_ref())
                            .and_then(|key| run_filters.get(&key.key).cloned())
                    });
                    // Map effective CLI/config/default dates into the report's configured format.
                    let s_dt = {
                        if let (Some(st_str), Some(report_conf)) =
                            (&effective_start_date, report_conf_opt)
                        {
                            if let Some(sk) = &report_conf.start_date_key {
                                if let Some(parsed) = crm_tool::utils::parse_flexible_date(st_str) {
                                    let parsed_dt = parsed.at(0, 0, 0, 0);
                                    Some(parsed_dt.strftime(&sk.format).to_string())
                                } else {
                                    effective_start_date.clone()
                                }
                            } else {
                                effective_start_date.clone()
                            }
                        } else {
                            effective_start_date.clone()
                        }
                    };

                    let e_dt = {
                        // Re-format the input end date for this report.
                        if let (Some(ed_str), Some(report_conf)) =
                            (&effective_end_date, report_conf_opt)
                        {
                            if let Some(ek) = &report_conf.end_date_key {
                                if let Some(parsed) = crm_tool::utils::parse_flexible_date(ed_str) {
                                    let parsed_dt = parsed.at(23, 59, 59, 0);
                                    Some(parsed_dt.strftime(&ek.format).to_string())
                                } else {
                                    effective_end_date.clone()
                                }
                            } else {
                                effective_end_date.clone()
                            }
                        } else {
                            effective_end_date.clone()
                        }
                    };

                    if let Some(report_conf) = report_conf_opt {
                        if let Some(sk) = &report_conf.start_date_key {
                            if let Some(s) = s_dt.clone() {
                                run_filters.insert(sk.key.clone(), s);
                            }
                        }
                        if let Some(ek) = &report_conf.end_date_key {
                            if let Some(e) = e_dt.clone() {
                                run_filters.insert(ek.key.clone(), e);
                            }
                        }
                    }

                    // Setup download dir for this tab
                    let date_suffix = if let Some(st) = effective_start_date.clone() {
                        st
                    } else {
                        ZonedDateTime::now().strftime("%d-%m-%Y").to_string()
                    };

                    let safe_report_name = sanitize_filename_component(&active_report_name);
                    let safe_date_suffix = sanitize_filename_component(&date_suffix);
                    let temp_dl_dir = {
                        let mut dir = executable_dir()?;
                        dir.push(format!(
                            "yasweb_downloads_tmp_{}_{}_{}_{}",
                            safe_report_name, safe_date_suffix, i, run_id
                        ));
                        fs::create_dir_all(&dir)
                            .await
                            .with_context(|| format!("Failed to create temporary download directory {:?}", dir))?;
                        dir
                    };
                    // The directory name includes this invocation's unique run id.
                    // Its guard cleans only this run's files on every return/error path.
                    let _temp_download_guard = TempDownloadDirGuard::new(temp_dl_dir.clone());

                    let temp_dl_dir_clone = temp_dl_dir.clone();

                    let mut final_filename = format!("{}_{}.xlsx", active_report_name, date_suffix);
                    if add_time_to_file {
                        let time_suffix = ZonedDateTime::now().strftime("%H%M%S").to_string();
                        final_filename = format!(
                            "{}_{}_{}.xlsx",
                            active_report_name, date_suffix, time_suffix
                        );
                    }

                    if config.api {
                        let operation_permit = if let Some(operation_limit) = &operation_limit {
                            tracing::trace!(
                                "Waiting for API-operation permit: report={}",
                                active_report_name
                            );
                            Some(
                                operation_limit
                                    .clone()
                                    .acquire_owned()
                                    .await
                                    .context("Failed to acquire YASWEB API concurrency permit")?,
                            )
                        } else {
                            None
                        };
                        let _operation_permit = operation_permit;
                        let client = api_client
                            .as_ref()
                            .context("Yasweb API mode was selected without an API client")?;
                        let report_filter_settings = config_clone
                            .reports
                            .get(&active_report_name_clone)
                            .map(|report| &report.filter_settings);
                        let report_result = client
                            .execute_report(
                                &active_report_name,
                                &active_report_type,
                                &run_filters,
                                report_filter_settings,
                            )
                            .await?;
                        let discovered_filters = report_result.discovered_filters.clone();

                        let safe_report_name = sanitize_filename_component(&active_report_name);
                        let safe_date_suffix = sanitize_filename_component(&date_suffix);
                        let temp_dl_dir = executable_dir()?.join(format!(
                            "yasweb_api_downloads_tmp_{}_{}_{}",
                            safe_report_name, safe_date_suffix, run_id
                        ));
                        fs::create_dir_all(&temp_dl_dir).await.with_context(|| {
                            format!(
                                "Failed to create temporary API export directory {:?}",
                                temp_dl_dir
                            )
                        })?;
                        let export_options = config_clone.export.clone();
                        let export_format = export_options.format.trim().to_ascii_lowercase();
                        let export_path = match export_format.as_str() {
                            "xlsx" => temp_dl_dir.join("api-report.xlsx"),
                            "csv" => temp_dl_dir.join("api-report.csv"),
                            other => anyhow::bail!(
                                "Unsupported Yasweb API export format '{}'; expected 'xlsx' or 'csv'",
                                other
                            ),
                        };
                        let export_path_for_write = export_path.clone();
                        tokio::task::spawn_blocking(move || {
                            write_report_export(&report_result, &export_path_for_write, &export_options)
                        })
                        .await
                        .context("Yasweb API report export task failed to join")??;

                        let final_out_dir = if let Some(ref path) = cli_download_path_clone {
                            PathBuf::from(path)
                        } else if let Some(report) =
                            config_clone.reports.get(&active_report_name_clone)
                        {
                            if let Some(ref path) = report.download_path {
                                PathBuf::from(path)
                            } else if let Some(ref path) = config_clone.download_path {
                                PathBuf::from(path)
                            } else {
                                executable_dir()?.join("downloads")
                            }
                        } else if let Some(ref path) = config_clone.download_path {
                            PathBuf::from(path)
                        } else {
                            executable_dir()?.join("downloads")
                        };
                        let temp_dl_dir_for_finalize = temp_dl_dir.clone();
                        let final_filename_for_finalize = final_filename.clone();
                        tokio::task::spawn_blocking(move || {
                            finalize_download(
                                &temp_dl_dir_for_finalize,
                                &final_out_dir,
                                &final_filename_for_finalize,
                            )
                        })
                        .await
                        .context("Yasweb API export finalization task failed to join")??;

                        {
                            let persist_path = config_path_clone.clone();
                            let persist_report = active_report_name_clone.clone();
                            let persist_report_type = active_report_type.clone();
                            let persist_result = tokio::task::spawn_blocking(move || {
                                persist_discovered_report(
                                    &persist_path,
                                    &persist_report,
                                    &persist_report_type,
                                    discovered_filters,
                                )
                            })
                            .await
                            .context("Failed to join API discovered-report persistence task")
                            .and_then(|result| result);
                            if let Err(error) = persist_result {
                                tracing::warn!(
                                    "Could not persist API-discovered report '{}' metadata: {:#}",
                                    active_report_name_clone,
                                    error
                                );
                            }
                        }

                        info!(
                            "YASWEB API export completed: report='{}' format='{}' file='{}'",
                            active_report_name_clone,
                            export_format,
                            final_filename
                        );
                        return Ok::<(), anyhow::Error>(());
                    }

                    let active_report_name_for_dir = active_report_name.clone();
                    let run_id_for_browser = run_id.clone();

                    let operation_permit = if let Some(operation_limit) = &operation_limit {
                        tracing::trace!("Waiting for browser-operation permit: report={} range={}..{}", active_report_name_task, start_dt, end_dt);
                        Some(operation_limit.clone().acquire_owned().await
                            .context("Failed to acquire YASWEB operation concurrency permit")?)
                    } else {
                        None
                    };
                    tracing::trace!("Spawning task for range: {} to {}", start_dt, end_dt);
                    tasks.push(tokio::task::spawn_blocking(move || -> Result<(DiscoveredReportFilters, PathBuf, String)> {
                        let _operation_permit = operation_permit;
                        let task_started = std::time::Instant::now();
                        tracing::info!("YASWEB TASK START: index={} report='{}' date_suffix='{}'", i, active_report_name_task, date_suffix);
                        tracing::info!("Starting browser tab automation for task {}...", i);

                        let executable_dir = crm_tool::utils::executable_dir()
                            .context("Failed to resolve executable directory for isolated Chrome profile")?;
                        let user_data_dir = report_profile_dir(
                            &executable_dir,
                            &active_report_name_for_dir,
                            &date_suffix,
                            i,
                            &run_id_for_browser,
                        );

                        let args = vec![
                            std::ffi::OsStr::new("--start-maximized"),
                            std::ffi::OsStr::new("--disable-session-crashed-bubble"),
                            std::ffi::OsStr::new("--no-first-run"),
                            std::ffi::OsStr::new("--disable-infobars"),
                            std::ffi::OsStr::new("--skip-reopen-last-pages"),
                            std::ffi::OsStr::new("--disable-background-timer-throttling"),
                            std::ffi::OsStr::new("--disable-backgrounding-occluded-windows"),
                            std::ffi::OsStr::new("--disable-renderer-backgrounding"),
                        ];

                        let launch_options = headless_chrome::LaunchOptions::default_builder()
                            .headless(config_task.headless)
                            .idle_browser_timeout(std::time::Duration::MAX)
                            .user_data_dir(Some(user_data_dir.clone()))
                            .args(args)
                            .build()
                            .map_err(|e| anyhow::anyhow!("Failed to build launch options: {e}"));

                        let launch_options = match launch_options {
                            Ok(opts) => opts,
                            Err(e) => {
                                error!("YASWEB TASK FAILED: configure_launch_options task={} error={:#}", i, e);
                                return Err(e.context("Failed to configure browser launch options"));
                            }
                        };

                        let browser = match headless_chrome::Browser::new(launch_options) {
                            Ok(b) => Arc::new(b),
                            Err(e) => {
                                error!("YASWEB TASK FAILED: launch_browser task={} error={:#}", i, e);
                                return Err(anyhow::anyhow!("Failed to launch browser: {e}"));
                            }
                        };

                        let res = match run_browser_tab(
                            browser.clone(),


                            &config_task,
                            &active_report_name_task,
                            &active_report_type_task,
                            &run_filters,
                            Some(temp_dl_dir.clone()),
                        ) {
                            Ok(filters) => {
                                tracing::info!(
                                    "Browser tab automation for task {} completed successfully.",
                                    i
                                );
                                filters
                            }
                            Err(e) => {
                                error!("YASWEB TASK FAILED: browser_automation task={} elapsed_ms={} error={:#}", i, task_started.elapsed().as_millis(), e);
                                eprintln!("Browser automation failed for task {}: {:#}", i, e);
                                drop(browser);
                                let _ = std::fs::remove_dir_all(&user_data_dir);
                                return Err(e.context(format!("Browser automation failed for task {}", i)));
                            }
                        };

                        drop(browser);
                        let _ = std::fs::remove_dir_all(&user_data_dir);
                        tracing::info!("YASWEB TASK END: status=SUCCESS task={} elapsed_ms={} discovered_filters={} dropdown_lists={}", i, task_started.elapsed().as_millis(), res.names.len(), res.options.len());
                        Ok((res, temp_dl_dir_clone, final_filename))
                    }));

                let results = futures_util::future::join_all(tasks).await;

                for task_result in results {
                    let (discovered_filters, temp_dl_dir, final_filename) = match task_result {
                        Ok(Ok(result)) => result,
                        Ok(Err(e)) => return Err(e.context("Yasweb browser task failed")),
                        Err(e) => return Err(anyhow::anyhow!("Yasweb browser task panicked or was cancelled: {e}")),
                    };
                    let final_out_dir = if let Some(ref path) = cli_download_path_clone {
                        PathBuf::from(path)
                    } else if let Some(report) = config_clone.reports.get(&active_report_name_clone) {
                        if let Some(ref path) = report.download_path {
                            PathBuf::from(path)
                        } else if let Some(ref path) = config_clone.download_path {
                            PathBuf::from(path)
                        } else {
                            let mut dir = executable_dir()?;
                            dir.push("downloads");
                            dir
                        }
                    } else if let Some(ref path) = config_clone.download_path {
                        PathBuf::from(path)
                    } else {
                        let mut dir = executable_dir()?;
                        dir.push("downloads");
                        dir
                    };

                    let finalization = tokio::task::spawn_blocking(move || {
                        finalize_download(&temp_dl_dir, &final_out_dir, &final_filename)
                    })
                    .await
                    .context("Yasweb download finalization task failed to join")?;
                    finalization.with_context(|| {
                        format!("Failed to finalize Yasweb report '{}'", active_report_name_clone)
                    })?;

                    {
                        let persist_path = config_path_clone.clone();
                        let persist_report = active_report_name_clone.clone();
                        let persist_report_type = active_report_type.clone();
                        let persist_result = tokio::task::spawn_blocking(move || {
                            persist_discovered_report(
                                &persist_path,
                                &persist_report,
                                &persist_report_type,
                                discovered_filters,
                            )
                        })
                        .await
                        .context("Failed to join discovered-report persistence task")
                        .and_then(|result| result);
                        if let Err(e) = persist_result {
                            tracing::warn!(
                                "Could not persist discovered report '{}' metadata: {:#}",
                                active_report_name_clone,
                                e
                            );
                        }
                    }
                }
            Ok::<(), anyhow::Error>(())
        });
    }

    // Reports may run concurrently, while the shared semaphore caps active browser operations.
    let report_results = futures_util::future::join_all(report_futures).await;
    for result in report_results {
        if let Err(e) = result {
            error!("YASWEB REPORT FAILED: {:#}", e);
            return Err(e);
        }
    }
    info!("YASWEB PROCESS END: status=SUCCESS");
    Ok(())
}

#[cfg(test)]
mod tests_yasweb_finalization {
    use super::*;
    use std::fs::File;

    #[test]
    fn temp_download_guard_cleans_only_its_own_invocation_directory() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("yasweb_downloads_tmp_run_a");
        let second = root.path().join("yasweb_downloads_tmp_run_b");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        std::fs::write(first.join("partial.csv"), b"partial").unwrap();
        std::fs::write(second.join("active.csv"), b"active").unwrap();

        let first_guard = TempDownloadDirGuard::new(first.clone());
        let second_guard = TempDownloadDirGuard::new(second.clone());
        drop(first_guard);

        assert!(
            !first.exists(),
            "failed invocation's temporary files must be removed"
        );
        assert!(
            second.join("active.csv").exists(),
            "cleanup must not touch a concurrent invocation's files"
        );
        drop(second_guard);
        assert!(!second.exists(), "each invocation cleans its own directory");
    }

    #[test]
    fn temp_download_guard_tolerates_successful_finalization_cleanup() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("yasweb_downloads_tmp_success");
        std::fs::create_dir_all(&source).unwrap();
        let guard = TempDownloadDirGuard::new(source.clone());
        std::fs::remove_dir_all(&source).unwrap();
        drop(guard);
        assert!(!source.exists());
    }

    #[test]
    fn run_ids_are_unique_even_when_the_clock_resolution_is_coarse() {
        assert_ne!(
            create_yasweb_run_id().unwrap(),
            create_yasweb_run_id().unwrap()
        );
    }

    #[test]
    fn concurrent_report_invocations_receive_distinct_chrome_profiles() {
        let root = Path::new("test-runtime");
        let first = report_profile_dir(root, "Appointment List", "25-11-2026", 0, "pid_1");
        let second = report_profile_dir(root, "Appointment List", "25-11-2026", 0, "pid_2");

        assert_ne!(first, second);
        assert!(first.starts_with(root.join("yasweb_chrome_data")));
        assert!(second.starts_with(root.join("yasweb_chrome_data")));
    }

    #[tokio::test]
    async fn configured_concurrency_semaphore_caps_active_browser_operations() {
        let limit = create_operation_limit(6).expect("positive concurrency creates a semaphore");
        let mut permits = Vec::new();
        for _ in 0..6 {
            permits.push(
                limit
                    .clone()
                    .acquire_owned()
                    .await
                    .expect("permit available"),
            );
        }

        assert!(limit.clone().try_acquire_owned().is_err());
        drop(permits.pop());
        assert!(limit.clone().try_acquire_owned().is_ok());
    }

    #[test]
    fn zero_concurrency_keeps_the_existing_unlimited_mode() {
        assert!(create_operation_limit(0).is_none());
    }

    #[test]
    fn cli_help_and_version_are_successful_exit_requests() {
        for flag in ["--help", "--version"] {
            let result = parse_cli_options(vec!["yasweb".to_string(), flag.to_string()]);
            assert!(
                matches!(result, Ok(None)),
                "{flag} should be handled as a successful display request"
            );
        }
    }

    #[test]
    fn cli_invalid_arguments_remain_errors() {
        let result = parse_cli_options(vec!["yasweb".to_string(), "--unknown-option".to_string()]);
        assert!(
            result.is_err(),
            "invalid CLI arguments must remain failures"
        );
    }

    #[test]
    fn filename_components_cannot_escape_their_directory() {
        assert_eq!(
            sanitize_filename_component("../../outside\\file.csv"),
            "____outside_file.csv"
        );
        assert_eq!(
            sanitize_filename_component("C:\\temp\\report.csv"),
            "C__temp_report.csv"
        );
        assert_eq!(
            sanitize_filename_component("report 🚀 data.xlsx"),
            "report 🚀 data.xlsx"
        );
        assert_eq!(sanitize_filename_component("..."), "report");
    }

    #[test]
    fn manifest_exposes_cached_dropdown_options_as_a_list() {
        let root = tempfile::tempdir().unwrap();
        let config_path = root.path().join("yasweb_config.json");
        let config = YaswebConfig {
            url: "https://example.test".to_string(),
            username: "test".to_string(),
            reports: HashMap::from([(
                "Appointments".to_string(),
                ReportConfig {
                    report_type: "Report Manager".to_string(),
                    filters: HashMap::from([("Hospital".to_string(), String::new())]),
                    filter_options: HashMap::from([(
                        "Hospital".to_string(),
                        vec!["Fakeeh".to_string(), "Neom".to_string()],
                    )]),
                    filter_settings: HashMap::new(),
                    start_date_key: None,
                    end_date_key: None,
                    download_path: None,
                },
            )]),
            ..YaswebConfig::default()
        };
        std::fs::write(&config_path, serde_json::to_string_pretty(&config).unwrap()).unwrap();

        let manifest = get_manifest(Some(config_path));
        let hospital = manifest
            .arguments
            .iter()
            .find(|argument| argument.name == "--filter-Hospital")
            .expect("Hospital filter should be exposed");

        assert_eq!(hospital.arg_type, crm_tool::manifest::ArgType::List);
        assert_eq!(
            hospital.options.as_ref().unwrap(),
            &vec!["Fakeeh".to_string(), "Neom".to_string()]
        );
    }

    #[test]
    fn manifest_merges_filter_options_across_reports() {
        let root = tempfile::tempdir().unwrap();
        let config_path = root.path().join("yasweb_config.json");
        let make_report = |options: Vec<String>| ReportConfig {
            report_type: "Report Manager".to_string(),
            filters: HashMap::from([("Hospital".to_string(), String::new())]),
            filter_options: HashMap::from([("Hospital".to_string(), options)]),
            filter_settings: HashMap::new(),
            start_date_key: None,
            end_date_key: None,
            download_path: None,
        };
        let config = YaswebConfig {
            url: "https://example.test".to_string(),
            username: "test".to_string(),
            reports: HashMap::from([
                (
                    "Appointments".to_string(),
                    make_report(vec!["Fakeeh".to_string(), "Neom".to_string()]),
                ),
                (
                    "Admissions".to_string(),
                    make_report(vec!["Cairo".to_string(), "Jeddah".to_string()]),
                ),
            ]),
            ..YaswebConfig::default()
        };
        std::fs::write(&config_path, serde_json::to_string_pretty(&config).unwrap()).unwrap();

        let manifest = get_manifest(Some(config_path));
        let hospital = manifest
            .arguments
            .iter()
            .find(|argument| argument.name == "--filter-Hospital")
            .expect("Hospital filter should be exposed");
        assert_eq!(hospital.arg_type, crm_tool::manifest::ArgType::List);
        assert_eq!(
            hospital.options.as_ref().unwrap(),
            &vec![
                "Cairo".to_string(),
                "Fakeeh".to_string(),
                "Jeddah".to_string(),
                "Neom".to_string()
            ]
        );
    }

    #[test]
    fn manifest_keeps_dropdown_options_when_another_report_has_no_cache() {
        let root = tempfile::tempdir().unwrap();
        let config_path = root.path().join("yasweb_config.json");
        let config = YaswebConfig {
            url: "https://example.test".to_string(),
            username: "test".to_string(),
            reports: HashMap::from([
                (
                    "Appointments".to_string(),
                    ReportConfig {
                        report_type: "Report Manager".to_string(),
                        filters: HashMap::from([("Hospital".to_string(), String::new())]),
                        filter_options: HashMap::from([(
                            "Hospital".to_string(),
                            vec!["Fakeeh".to_string(), "Neom".to_string()],
                        )]),
                        filter_settings: HashMap::new(),
                        start_date_key: None,
                        end_date_key: None,
                        download_path: None,
                    },
                ),
                (
                    "Admissions".to_string(),
                    ReportConfig {
                        report_type: "Report Manager".to_string(),
                        filters: HashMap::from([("Hospital".to_string(), String::new())]),
                        filter_options: HashMap::new(),
                        filter_settings: HashMap::new(),
                        start_date_key: None,
                        end_date_key: None,
                        download_path: None,
                    },
                ),
            ]),
            ..YaswebConfig::default()
        };
        std::fs::write(&config_path, serde_json::to_string_pretty(&config).unwrap()).unwrap();

        let manifest = get_manifest(Some(config_path));
        let hospital = manifest
            .arguments
            .iter()
            .find(|argument| argument.name == "--filter-Hospital")
            .unwrap();

        assert_eq!(hospital.arg_type, crm_tool::manifest::ArgType::List);
        assert_eq!(
            hospital.options.as_ref().unwrap(),
            &vec!["Fakeeh".to_string(), "Neom".to_string()]
        );
    }

    #[test]
    fn dynamic_filter_flags_are_normalized_to_the_supported_filters_json_argument() {
        let args = normalize_filter_cli_args(vec![
            "yasweb".to_string(),
            "--name".to_string(),
            "OPD".to_string(),
            "--filter-Hospital".to_string(),
            "Fakeeh".to_string(),
            "--filter-Region=Jeddah".to_string(),
            "--start-date".to_string(),
            "2026-10-31".to_string(),
        ])
        .unwrap();
        let parsed = YaswebCliOptions::try_parse_from(args).unwrap();

        let filters: HashMap<String, String> =
            serde_json::from_str(parsed.filters.as_deref().unwrap()).unwrap();
        assert_eq!(filters.get("Hospital").map(String::as_str), Some("Fakeeh"));
        assert_eq!(filters.get("Region").map(String::as_str), Some("Jeddah"));
        assert_eq!(parsed.start_date.as_deref(), Some("2026-10-31"));
    }

    #[test]
    fn dynamic_filter_flags_merge_with_legacy_filters_json() {
        let args = normalize_filter_cli_args(vec![
            "yasweb".to_string(),
            "--filters".to_string(),
            r#"{"Region":"Jeddah"}"#.to_string(),
            "--filter-Hospital".to_string(),
            "Fakeeh".to_string(),
        ])
        .unwrap();
        let parsed = YaswebCliOptions::try_parse_from(args).unwrap();
        let filters: HashMap<String, String> =
            serde_json::from_str(parsed.filters.as_deref().unwrap()).unwrap();

        assert_eq!(filters.get("Region").map(String::as_str), Some("Jeddah"));
        assert_eq!(filters.get("Hospital").map(String::as_str), Some("Fakeeh"));
    }

    #[test]
    fn dynamic_filter_cli_rejects_a_missing_value() {
        let error =
            normalize_filter_cli_args(vec!["yasweb".to_string(), "--filter-Hospital".to_string()])
                .unwrap_err();

        assert!(error
            .to_string()
            .contains("--filter-Hospital requires a value"));
    }

    #[tokio::test]
    async fn concurrent_filter_updates_preserve_both_reports() {
        let root = tempfile::tempdir().unwrap();
        let config_path = root.path().join("yasweb_config.json");
        let config = YaswebConfig {
            url: "https://example.test".to_string(),
            username: "test".to_string(),
            reports: std::collections::HashMap::from([
                (
                    "first".to_string(),
                    ReportConfig {
                        report_type: "Standard Report".to_string(),
                        filters: HashMap::from([("HOSPITAL".to_string(), String::new())]),
                        filter_options: std::collections::HashMap::new(),
                        filter_settings: HashMap::new(),
                        start_date_key: None,
                        end_date_key: None,
                        download_path: None,
                    },
                ),
                (
                    "second".to_string(),
                    ReportConfig {
                        report_type: "Standard Report".to_string(),
                        filters: std::collections::HashMap::new(),
                        filter_options: std::collections::HashMap::new(),
                        filter_settings: HashMap::new(),
                        start_date_key: None,
                        end_date_key: None,
                        download_path: None,
                    },
                ),
            ]),
            ..YaswebConfig::default()
        };
        std::fs::write(&config_path, serde_json::to_string_pretty(&config).unwrap()).unwrap();
        let first_path = config_path.clone();
        let second_path = config_path.clone();
        let first = std::thread::spawn(move || {
            persist_discovered_report(
                &first_path,
                "first",
                "Standard Report",
                DiscoveredReportFilters {
                    names: vec!["filter_a".to_string(), "Hospital".to_string()],
                    options: HashMap::from([(
                        "Hospital".to_string(),
                        vec!["Fakeeh".to_string(), "Neom".to_string()],
                    )]),
                },
            )
        });
        let second = std::thread::spawn(move || {
            persist_discovered_report(
                &second_path,
                "second",
                "Standard Report",
                DiscoveredReportFilters {
                    names: vec!["filter_b".to_string()],
                    options: HashMap::new(),
                },
            )
        });
        first.join().unwrap().unwrap();
        second.join().unwrap().unwrap();

        let saved: YaswebConfig =
            serde_json::from_str(&std::fs::read_to_string(&config_path).unwrap()).unwrap();
        assert!(saved.reports["first"].filters.contains_key("filter_a"));
        assert!(saved.reports["first"]
            .filter_settings
            .contains_key("filter_a"));
        assert!(saved.reports["first"].filters.contains_key("HOSPITAL"));
        assert!(!saved.reports["first"].filters.contains_key("Hospital"));
        assert_eq!(
            saved.reports["first"].filter_options["HOSPITAL"],
            vec!["Fakeeh".to_string(), "Neom".to_string()]
        );
        assert!(saved.reports["second"].filters.contains_key("filter_b"));
        assert!(saved.reports["second"]
            .filter_settings
            .contains_key("filter_b"));
    }

    #[test]
    fn newly_discovered_reports_are_registered_at_the_end_of_report_order() {
        let root = tempfile::tempdir().unwrap();
        let config_path = root.path().join("yasweb_config.json");
        let existing = ReportConfig {
            report_type: "Report Manager".to_string(),
            filters: HashMap::new(),
            filter_options: HashMap::new(),
            filter_settings: HashMap::new(),
            start_date_key: None,
            end_date_key: None,
            download_path: None,
        };
        let config = YaswebConfig {
            reports: HashMap::from([("Existing".to_string(), existing)]),
            report_order: vec!["Existing".to_string()],
            ..YaswebConfig::default()
        };
        std::fs::write(&config_path, serde_json::to_string_pretty(&config).unwrap()).unwrap();

        persist_discovered_report(
            &config_path,
            "New Report",
            "Standard Report",
            DiscoveredReportFilters {
                names: vec!["Department".to_string()],
                options: HashMap::new(),
            },
        )
        .unwrap();

        let saved: YaswebConfig =
            serde_json::from_str(&std::fs::read_to_string(&config_path).unwrap()).unwrap();
        assert_eq!(saved.report_order, vec!["Existing", "New Report"]);
        assert_eq!(saved.reports["New Report"].report_type, "Standard Report");
        assert!(saved.reports["New Report"]
            .filters
            .contains_key("Department"));
    }

    #[test]
    fn invalid_config_is_not_replaced_when_persisting_discovered_filters() {
        let root = tempfile::tempdir().unwrap();
        let config_path = root.path().join("yasweb_config.json");
        let invalid = "{ invalid json";
        std::fs::write(&config_path, invalid).unwrap();
        assert!(persist_discovered_report(
            &config_path,
            "first",
            "Standard Report",
            DiscoveredReportFilters {
                names: vec!["filter_a".to_string()],
                options: HashMap::new()
            },
        )
        .is_err());
        assert_eq!(std::fs::read_to_string(&config_path).unwrap(), invalid);
    }
    use std::io::Write;

    #[test]
    fn reports_with_date_keys_require_both_configured_dates() {
        let report = ReportConfig {
            report_type: "Report Manager".to_string(),
            filters: HashMap::new(),
            filter_options: HashMap::new(),
            filter_settings: HashMap::new(),
            start_date_key: Some(yasweb_app::yasweb::config::DateKeyConfig {
                key: "From Date".to_string(),
                format: "%d-%b-%Y".to_string(),
            }),
            end_date_key: Some(yasweb_app::yasweb::config::DateKeyConfig {
                key: "To Date".to_string(),
                format: "%d-%b-%Y".to_string(),
            }),
            download_path: None,
        };
        assert!(validate_report_date_range("Appointments", Some(&report), None, None).is_err());
        assert!(validate_report_date_range(
            "Appointments",
            Some(&report),
            Some("2026-11-01"),
            None
        )
        .is_err());
        assert!(validate_report_date_range(
            "Appointments",
            Some(&report),
            Some("2026-11-01"),
            Some("2026-11-30")
        )
        .is_ok());

        let optional_dates = ReportConfig {
            filter_settings: HashMap::from([
                (
                    "From Date".to_string(),
                    FilterSettings {
                        mandatory: Some(false),
                        default: None,
                    },
                ),
                (
                    "To Date".to_string(),
                    FilterSettings {
                        mandatory: Some(false),
                        default: None,
                    },
                ),
            ]),
            ..report.clone()
        };
        assert!(
            validate_report_date_range("Appointments", Some(&optional_dates), None, None).is_ok()
        );
    }

    #[test]
    fn reports_with_date_keys_reject_unparseable_dates() {
        let report = ReportConfig {
            report_type: "Report Manager".to_string(),
            filters: HashMap::new(),
            filter_options: HashMap::new(),
            filter_settings: HashMap::new(),
            start_date_key: Some(yasweb_app::yasweb::config::DateKeyConfig {
                key: "From Date".to_string(),
                format: "%d-%b-%Y".to_string(),
            }),
            end_date_key: Some(yasweb_app::yasweb::config::DateKeyConfig {
                key: "To Date".to_string(),
                format: "%d-%b-%Y".to_string(),
            }),
            download_path: None,
        };
        assert!(validate_report_date_range(
            "Appointments",
            Some(&report),
            Some("not-a-date"),
            Some("2026-11-30")
        )
        .is_err());
    }

    #[test]
    fn finalize_download_keeps_sanitized_filename_inside_output_directory() {
        let root = tempfile::tempdir().unwrap();
        let src_dir = root.path().join("source");
        let dst_dir = root.path().join("destination");
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::write(src_dir.join("report.xlsx"), b"safe report").unwrap();

        finalize_download(&src_dir, &dst_dir, "../outside.xlsx").unwrap();

        let output_files = std::fs::read_dir(&dst_dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| {
                        ext.eq_ignore_ascii_case("xlsx")
                            || ext.eq_ignore_ascii_case("xls")
                            || ext.eq_ignore_ascii_case("csv")
                    })
            })
            .collect::<Vec<_>>();
        assert_eq!(output_files.len(), 1, "expected exactly one report file");
        let directory_entries = std::fs::read_dir(&dst_dir).unwrap().count();
        assert_eq!(
            directory_entries, 1,
            "the output directory must not contain lock artifacts"
        );
        assert_eq!(output_files[0].parent(), Some(dst_dir.as_path()));
        assert_ne!(
            output_files[0].file_name().and_then(|name| name.to_str()),
            Some("outside.xlsx"),
            "the output filename must not escape sanitization"
        );
        assert!(!root.path().join("outside.xlsx").exists());
    }

    #[test]
    fn test_finalize_download_rename_success() {
        let tmp = std::env::temp_dir();
        let src_dir = tmp.join("yasweb_test_src_1");
        let dst_dir = tmp.join("yasweb_test_dst_1");
        std::fs::create_dir_all(&src_dir).unwrap();

        let src_file = src_dir.join("temp.xlsx");
        let mut f = File::create(&src_file).unwrap();
        f.write_all(b"test data").unwrap();

        finalize_download(&src_dir, &dst_dir, "final_report.xlsx").unwrap();

        assert!(dst_dir.join("final_report.xlsx").exists());
        assert!(!src_dir.exists()); // src dir is removed
        std::fs::remove_dir_all(&dst_dir).unwrap();
    }

    #[test]
    fn test_finalize_download_missing_source() {
        let tmp = std::env::temp_dir();
        let src_dir = tmp.join("yasweb_test_src_missing");
        let dst_dir = tmp.join("yasweb_test_dst_missing");
        // A missing download directory is a failed report finalization, not success.
        assert!(finalize_download(&src_dir, &dst_dir, "final_report.xlsx").is_err());
        assert!(!dst_dir.join("final_report.xlsx").exists());
    }

    #[test]
    fn test_finalize_download_preserves_source_when_destination_cannot_be_written() {
        let root = tempfile::tempdir().unwrap();
        let src_dir = root.path().join("source");
        let dst_file = root.path().join("destination_is_a_file");
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::write(src_dir.join("report.xlsx"), b"report contents").unwrap();
        std::fs::write(&dst_file, b"not a directory").unwrap();

        assert!(finalize_download(&src_dir, &dst_file, "final.xlsx").is_err());
        assert!(src_dir.join("report.xlsx").exists());
        assert_eq!(
            std::fs::read(src_dir.join("report.xlsx")).unwrap(),
            b"report contents"
        );
    }

    #[test]
    fn test_finalize_download_unicode_spaces() {
        let tmp = std::env::temp_dir();
        let src_dir = tmp.join("yasweb_test_src_uni");
        let dst_dir = tmp.join("yasweb test 🚀 dst");
        std::fs::create_dir_all(&src_dir).unwrap();

        let src_file = src_dir.join("data.csv"); // tests extension swap
        let mut f = File::create(&src_file).unwrap();
        f.write_all(b"test").unwrap();

        finalize_download(&src_dir, &dst_dir, "report 🚀 data.xlsx").unwrap();

        // because the source is csv, it replaces .xlsx with .csv in the final name
        assert!(dst_dir.join("report 🚀 data.csv").exists());
        std::fs::remove_dir_all(&dst_dir).unwrap();
    }

    #[test]
    fn test_finalize_download_overwrite_existing() {
        let tmp = std::env::temp_dir();
        let src_dir = tmp.join("yasweb_test_src_ow");
        let dst_dir = tmp.join("yasweb_test_dst_ow");
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::create_dir_all(&dst_dir).unwrap();

        let src_file = src_dir.join("temp.xlsx");
        File::create(&src_file)
            .unwrap()
            .write_all(b"new data")
            .unwrap();

        let dst_file = dst_dir.join("final.xlsx");
        File::create(&dst_file)
            .unwrap()
            .write_all(b"old data")
            .unwrap();

        finalize_download(&src_dir, &dst_dir, "final.xlsx").unwrap();

        let original = std::fs::read_to_string(&dst_file).unwrap();
        let collision_copy = std::fs::read_to_string(dst_dir.join("final (1).xlsx")).unwrap();
        assert_eq!(original, "old data");
        assert_eq!(collision_copy, "new data");
        std::fs::remove_dir_all(&dst_dir).unwrap();
    }
}
