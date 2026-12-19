use anyhow::{Context, Result};
use std::collections::HashMap;

use crate::runner::config::RegisteredApp;
use crate::runner::engine::logging::TaskLogger;
use crate::runner::engine::process::{run_process, ProcessContext};
use crate::runner::engine::validation::{resolve_executable, resolve_relative_to_exe_dir};

const MANIFEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Reject an inverted ISO date range passed directly to an external app.
/// Other date formats are left to the target app because their semantics may differ.
fn validate_explicit_date_range(args: &HashMap<String, String>) -> Result<()> {
    let (Some(start), Some(end)) = (args.get("--start-date"), args.get("--end-date")) else {
        return Ok(());
    };
    let (Ok(start), Ok(end)) = (
        chrono::NaiveDate::parse_from_str(start.trim(), "%Y-%m-%d"),
        chrono::NaiveDate::parse_from_str(end.trim(), "%Y-%m-%d"),
    ) else {
        return Ok(());
    };
    if start > end {
        anyhow::bail!(
            "Invalid date range before launching external app: --start-date ({}) is after --end-date ({})",
            start,
            end
        );
    }
    Ok(())
}

/// Discover conventional start/end date argument names from an app's manifest.
/// Only date-like arguments with an unambiguous start/from or end/to name are used.
fn date_args_from_manifest(manifest: &serde_json::Value) -> (Option<String>, Option<String>) {
    let Some(arguments) = manifest
        .get("arguments")
        .and_then(serde_json::Value::as_array)
    else {
        return (None, None);
    };

    let mut start = None;
    let mut end = None;
    for arg in arguments {
        let Some(name) = arg.get("name").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let normalized = name
            .trim()
            .trim_start_matches('-')
            .to_ascii_lowercase()
            .replace('_', "-");
        let words: Vec<&str> = normalized.split('-').collect();
        let is_date_argument = arg.get("arg_type").and_then(serde_json::Value::as_str)
            == Some("date_var")
            || (words.contains(&"date")
                && (words
                    .iter()
                    .any(|word| matches!(*word, "start" | "from" | "end" | "to"))));
        if !is_date_argument {
            continue;
        }
        if start.is_none()
            && (words.iter().any(|word| *word == "start" || *word == "from"))
            && words.contains(&"date")
        {
            start = Some(name.to_string());
        } else if end.is_none()
            && (words.iter().any(|word| *word == "end" || *word == "to"))
            && words.contains(&"date")
        {
            end = Some(name.to_string());
        }
    }
    (start, end)
}

fn manifest_has_argument(manifest: &serde_json::Value, arg_name: &str) -> bool {
    manifest
        .get("arguments")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|arguments| {
            arguments
                .iter()
                .any(|arg| arg.get("name").and_then(serde_json::Value::as_str) == Some(arg_name))
        })
}

fn manifest_argument_is_available(
    manifest: &serde_json::Value,
    arg_name: &str,
    effective_args: &HashMap<String, String>,
) -> bool {
    manifest_has_argument(manifest, arg_name)
        && manifest_arg_dependencies_satisfied(manifest, arg_name, effective_args)
}

/// Check whether a manifest argument's declared dependencies are satisfied by the
/// arguments already configured for this invocation. Unknown arguments remain allowed
/// for backward compatibility with apps that do not expose a manifest.
fn manifest_arg_dependencies_satisfied(
    manifest: &serde_json::Value,
    arg_name: &str,
    effective_args: &HashMap<String, String>,
) -> bool {
    let Some(arg) = manifest
        .get("arguments")
        .and_then(serde_json::Value::as_array)
        .and_then(|args| {
            args.iter()
                .find(|arg| arg.get("name").and_then(serde_json::Value::as_str) == Some(arg_name))
        })
    else {
        return true;
    };

    let Some(dependencies) = arg.get("depends_on").and_then(serde_json::Value::as_object) else {
        return true;
    };

    dependencies
        .iter()
        .all(|(dependency_name, allowed_values)| {
            let Some(actual_value) = effective_args.get(dependency_name) else {
                return false;
            };
            let parent_is_multi_list = manifest
                .get("arguments")
                .and_then(serde_json::Value::as_array)
                .and_then(|arguments| {
                    arguments.iter().find(|candidate| {
                        candidate.get("name").and_then(serde_json::Value::as_str)
                            == Some(dependency_name.as_str())
                    })
                })
                .and_then(|parent| parent.get("arg_type"))
                .and_then(serde_json::Value::as_str)
                == Some("multi_list");
            let actual_values = if parent_is_multi_list {
                actual_value.split(',').map(str::trim).collect::<Vec<_>>()
            } else {
                vec![actual_value.as_str()]
            };
            allowed_values.as_array().is_some_and(|values| {
                values
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .any(|allowed| actual_values.contains(&allowed))
            })
        })
}

/// Remove configured arguments whose manifest dependencies do not match this invocation.
fn remove_unavailable_manifest_args(
    manifest: &serde_json::Value,
    effective_args: &mut HashMap<String, String>,
) {
    let Some(arguments) = manifest
        .get("arguments")
        .and_then(serde_json::Value::as_array)
    else {
        return;
    };

    let unavailable: Vec<String> = arguments
        .iter()
        .filter_map(|arg| {
            let name = arg.get("name").and_then(serde_json::Value::as_str)?;
            let has_dependencies = arg
                .get("depends_on")
                .and_then(serde_json::Value::as_object)
                .is_some_and(|dependencies| !dependencies.is_empty());
            (has_dependencies
                && effective_args.contains_key(name)
                && !manifest_arg_dependencies_satisfied(manifest, name, effective_args))
            .then(|| name.to_string())
        })
        .collect();

    for name in unavailable {
        effective_args.remove(&name);
    }
}

fn insert_period_args(
    effective_args: &mut HashMap<String, String>,
    start_arg: Option<String>,
    end_arg: Option<String>,
    start_date: &str,
    end_date: &str,
) {
    if let Some(arg) = start_arg {
        effective_args.insert(arg, start_date.to_string());
    }
    if let Some(arg) = end_arg {
        effective_args.insert(arg, end_date.to_string());
    }
}

/// Use the registered app config as a fallback while allowing an action-level
/// --config argument to override it.
fn apply_registered_config_fallback(
    effective_args: &mut HashMap<String, String>,
    registered_config_path: &str,
) {
    if registered_config_path.trim().is_empty()
        || effective_args
            .get("--config")
            .is_some_and(|path| !path.trim().is_empty())
    {
        return;
    }

    let resolved = resolve_relative_to_exe_dir(registered_config_path);
    effective_args.insert(
        "--config".to_string(),
        resolved.to_string_lossy().into_owned(),
    );
}

/// Returns whether this invocation's manifest exposes an applicable start/end date argument.
pub async fn supports_periodization(
    logger: &TaskLogger,
    app: &RegisteredApp,
    spec: &crate::runner::config::ExternalAppSpec,
) -> bool {
    if spec
        .args
        .values()
        .any(|value| value.contains("{start_date}") || value.contains("{end_date}"))
    {
        return true;
    }

    let (discovered_start, discovered_end, manifest) = discover_date_args(logger, app).await;
    let start = spec
        .start_date_arg
        .as_deref()
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .or(discovered_start)
        .filter(|name| {
            manifest
                .as_ref()
                .is_none_or(|value| manifest_argument_is_available(value, name, &spec.args))
        });
    let end = spec
        .end_date_arg
        .as_deref()
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .or(discovered_end)
        .filter(|name| {
            manifest
                .as_ref()
                .is_none_or(|value| manifest_argument_is_available(value, name, &spec.args))
        });
    start.is_some() || end.is_some()
}

async fn discover_date_args(
    logger: &TaskLogger,
    app: &RegisteredApp,
) -> (Option<String>, Option<String>, Option<serde_json::Value>) {
    if app.plugin_api_version.is_none() {
        return (None, None, None);
    }

    let executable = resolve_executable(&app.executable_path);
    let mut command = tokio::process::Command::new(executable);
    crate::runner::engine::process::configure_hidden_console(command.as_std_mut());
    command
        .arg("--manifest")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);

    match tokio::time::timeout(MANIFEST_TIMEOUT, command.output()).await {
        Ok(Ok(output)) if output.status.success() => {
            match serde_json::from_slice::<serde_json::Value>(&output.stdout) {
                Ok(manifest) => {
                    let (start, end) = date_args_from_manifest(&manifest);
                    (start, end, Some(manifest))
                }
                Err(error) => {
                    logger
                        .log(&format!(
                            "Could not parse manifest for app '{}': {}",
                            app.name, error
                        ))
                        .await;
                    (None, None, None)
                }
            }
        }
        Ok(Ok(output)) => {
            logger
                .log(&format!(
                    "Manifest discovery for app '{}' exited with status {}",
                    app.name, output.status
                ))
                .await;
            (None, None, None)
        }
        Ok(Err(error)) => {
            logger
                .log(&format!(
                    "Could not read manifest for app '{}': {}",
                    app.name, error
                ))
                .await;
            (None, None, None)
        }
        Err(_) => {
            logger
                .log(&format!(
                    "Manifest discovery timed out for app '{}'",
                    app.name
                ))
                .await;
            (None, None, None)
        }
    }
}

fn validate_process_plugin_manifest_schema(manifest: &serde_json::Value) -> Result<()> {
    let typed_manifest =
        serde_json::from_value::<crm_tool::manifest::AppManifest>(manifest.clone())
            .context("Process plugin manifest does not match the AppManifest schema")?;
    typed_manifest
        .validate()
        .context("Process plugin manifest failed structural validation")
}

fn validate_process_plugin_manifest(
    manifest: &serde_json::Value,
    expected_version: u32,
) -> Result<()> {
    let raw_version = manifest
        .get("plugin_api_version")
        .context("Process plugin manifest is missing plugin_api_version")?;
    let version = raw_version
        .as_u64()
        .and_then(|value| u32::try_from(value).ok())
        .context("Process plugin manifest has an invalid plugin_api_version")?;
    if version != expected_version {
        anyhow::bail!(
            "Process plugin API version {} does not match the registered version {}",
            version,
            expected_version
        );
    }
    Ok(())
}

async fn validate_process_plugin_compatibility(
    app: &RegisteredApp,
    executable: &std::path::Path,
) -> Result<()> {
    let Some(expected_version) = app.plugin_api_version else {
        // Legacy external applications do not need a --manifest probe.
        return Ok(());
    };

    let supported_version = crate::manifest::PROCESS_PLUGIN_API_VERSION;
    if expected_version != supported_version {
        anyhow::bail!(
            "Registered process plugin API version {} is incompatible with Runner (supported version {})",
            expected_version,
            supported_version
        );
    }

    let mut command = tokio::process::Command::new(executable);
    crate::runner::engine::process::configure_hidden_console(command.as_std_mut());
    command
        .arg("--manifest")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);

    let output = tokio::time::timeout(MANIFEST_TIMEOUT, command.output())
        .await
        .context("Timed out while discovering process plugin manifest")?
        .with_context(|| format!("Could not start process plugin '{}' manifest", app.name))?;
    if !output.status.success() {
        anyhow::bail!(
            "Process plugin '{}' manifest command exited with status {}",
            app.name,
            output.status
        );
    }
    let manifest = serde_json::from_slice::<serde_json::Value>(&output.stdout)
        .context("Could not parse process plugin manifest JSON")?;
    validate_process_plugin_manifest_schema(&manifest)?;
    validate_process_plugin_manifest(&manifest, expected_version)
        .with_context(|| format!("Process plugin '{}' is not compatible", app.name))
}

pub async fn run_external_app(
    logger: &TaskLogger,
    app: &RegisteredApp,
    spec: &crate::runner::config::ExternalAppSpec,
    period: Option<&crate::runner::config::ExecutionPeriod>,
    timeout_seconds: u64,
) -> Result<()> {
    let resolved_executable = resolve_executable(&app.executable_path);
    logger
        .log(&format!(
            "TARGET EXECUTABLE: name='{}' path='{}'",
            app.name,
            resolved_executable.display()
        ))
        .await;
    if app.plugin_api_version.is_some() {
        let mut command = tokio::process::Command::new(&resolved_executable);
        crate::runner::engine::process::configure_hidden_console(command.as_std_mut());
        match command.arg("--build-info").output().await {
            Ok(output) if output.status.success() => {
                match serde_json::from_slice::<serde_json::Value>(&output.stdout) {
                    Ok(metadata) => {
                        let target_name =
                            metadata.get("app_name").and_then(serde_json::Value::as_str);
                        let target_commit = metadata
                            .get("build_commit")
                            .and_then(serde_json::Value::as_str);
                        match (target_name, target_commit) {
                            (Some(name), Some(commit))
                                if matches!(commit.len(), 40 | 64)
                                    && commit.bytes().all(|byte| byte.is_ascii_hexdigit()) =>
                            {
                                logger
                                    .log(&format!(
                                        "TARGET BUILD METADATA: app_name={} build_commit={}",
                                        name, commit
                                    ))
                                    .await;
                            }
                            _ => {
                                logger
                                    .log(&format!(
                                        "TARGET BUILD METADATA probe returned incomplete or invalid metadata for '{}'",
                                        app.name
                                    ))
                                    .await;
                            }
                        }
                    }
                    Err(error) => {
                        logger
                            .log(&format!(
                                "TARGET BUILD METADATA probe returned invalid JSON for '{}': {}",
                                app.name, error
                            ))
                            .await;
                    }
                }
            }
            Ok(output) => {
                logger
                    .log(&format!(
                        "TARGET BUILD METADATA probe unavailable for '{}' (exit status {})",
                        app.name, output.status
                    ))
                    .await;
            }
            Err(error) => {
                logger
                    .log(&format!(
                        "TARGET BUILD METADATA probe could not start for '{}': {}",
                        app.name, error
                    ))
                    .await;
            }
        }
    }
    validate_process_plugin_compatibility(app, &resolved_executable).await?;
    let mut command = tokio::process::Command::new(&resolved_executable);

    let args = &spec.args;
    let mut effective_args = HashMap::new();
    let (start_str, end_str) = if let Some(p) = period {
        (
            p.start_date.format("%Y-%m-%d").to_string(),
            p.end_date.format("%Y-%m-%d").to_string(),
        )
    } else {
        (String::new(), String::new())
    };

    for (k, v) in args {
        let mut new_v = v.clone();
        if period.is_some() {
            new_v = new_v
                .replace("{start_date}", &start_str)
                .replace("{end_date}", &end_str);
        }
        effective_args.insert(k.clone(), new_v);
    }

    apply_registered_config_fallback(&mut effective_args, &app.config_path);

    // Filter stale configured values too, not only arguments that Runner discovers
    // for automatic date periodization. This prevents unavailable flags from leaking
    // into the launched process when an old task config still contains them.
    let discovered = discover_date_args(logger, app).await;
    let manifest = discovered.2.as_ref();
    if let Some(manifest) = manifest {
        remove_unavailable_manifest_args(manifest, &mut effective_args);
    }

    if period.is_some() {
        // Explicit mappings take precedence, while manifest dependencies still
        // determine whether a configured argument is valid for this invocation.
        let start_arg = spec
            .start_date_arg
            .as_deref()
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .filter(|name| {
                manifest.is_none_or(|m| manifest_argument_is_available(m, name, &effective_args))
            })
            .or_else(|| {
                discovered.0.filter(|name| {
                    manifest
                        .is_none_or(|m| manifest_argument_is_available(m, name, &effective_args))
                })
            });
        let end_arg = spec
            .end_date_arg
            .as_deref()
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .filter(|name| {
                manifest.is_none_or(|m| manifest_argument_is_available(m, name, &effective_args))
            })
            .or_else(|| {
                discovered.1.filter(|name| {
                    manifest
                        .is_none_or(|m| manifest_argument_is_available(m, name, &effective_args))
                })
            });

        let start_arg_name = start_arg.clone();
        let end_arg_name = end_arg.clone();
        insert_period_args(
            &mut effective_args,
            start_arg,
            end_arg,
            &start_str,
            &end_str,
        );
        logger
            .log(&format!(
                "Resolved date arguments for app '{}': start_arg={:?}, start_date={}, end_arg={:?}, end_date={}",
                app.name, start_arg_name, start_str, end_arg_name, end_str
            ))
            .await;
    }

    validate_explicit_date_range(&effective_args)?;

    let mut sorted_keys: Vec<&String> = effective_args.keys().collect();
    sorted_keys.sort_by(|a, b| {
        if a.as_str() == "-c" {
            std::cmp::Ordering::Less
        } else if b.as_str() == "-c" {
            std::cmp::Ordering::Greater
        } else {
            a.cmp(b)
        }
    });

    for k in sorted_keys {
        let v = &effective_args[k];
        if v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("on") {
            command.arg(k);
        } else if v.eq_ignore_ascii_case("false") || v.eq_ignore_ascii_case("off") {
            // omit
        } else if v.trim().is_empty() {
            // Do not add the flag at all if its value is empty
        } else {
            command.arg(k).arg(v);
        }
    }

    // Do not write task command lines or arguments to runner.log.

    let ctx = ProcessContext {
        logger,
        command_str: format!(
            "external app '{}' ({})",
            app.name,
            resolved_executable.display()
        ),
        timeout_seconds,
        cmd: command,
    };

    run_process(ctx).await.with_context(|| {
        format!(
            "external app '{}' failed ({})",
            app.name,
            resolved_executable.display(),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::{
        apply_registered_config_fallback, date_args_from_manifest, discover_date_args,
        insert_period_args, manifest_arg_dependencies_satisfied, manifest_argument_is_available,
        remove_unavailable_manifest_args, validate_process_plugin_compatibility,
        validate_process_plugin_manifest, validate_process_plugin_manifest_schema, RegisteredApp,
    };
    use std::collections::HashMap;

    #[test]
    fn accepts_matching_process_plugin_manifest_version() {
        assert!(validate_process_plugin_manifest(
            &serde_json::json!({
                "name": "Current plugin",
                "description": "Test plugin",
                "plugin_api_version": 1,
                "arguments": []
            }),
            1
        )
        .is_ok());
    }

    #[test]
    fn rejects_invalid_manifest_structure_before_registration() {
        let invalid = serde_json::json!({
            "name": "",
            "description": "Invalid plugin",
            "plugin_api_version": 1,
            "arguments": []
        });
        assert!(validate_process_plugin_manifest_schema(&invalid)
            .unwrap_err()
            .to_string()
            .contains("structural validation"));
    }

    #[test]
    fn rejects_duplicate_argument_names_in_registered_plugin_manifest() {
        let invalid = serde_json::json!({
            "name": "Duplicate arguments",
            "description": "Invalid plugin",
            "plugin_api_version": 1,
            "arguments": [
                { "name": "--mode", "arg_type": "string", "required": false },
                { "name": "--mode", "arg_type": "boolean", "required": false }
            ]
        });
        assert!(validate_process_plugin_manifest_schema(&invalid)
            .unwrap_err()
            .to_string()
            .contains("structural validation"));
    }

    #[test]
    fn rejects_missing_process_plugin_version_when_registry_opts_in() {
        let missing =
            validate_process_plugin_manifest(&serde_json::json!({"name": "Unversioned plugin"}), 1)
                .unwrap_err();
        assert!(missing.to_string().contains("missing plugin_api_version"));
    }

    #[test]
    fn rejects_incompatible_or_malformed_process_plugin_versions() {
        let incompatible = validate_process_plugin_manifest(
            &serde_json::json!({
                "plugin_api_version": 2
            }),
            1,
        )
        .unwrap_err();
        assert!(incompatible
            .to_string()
            .contains("does not match the registered version"));

        let malformed = validate_process_plugin_manifest(
            &serde_json::json!({
                "plugin_api_version": "1"
            }),
            1,
        )
        .unwrap_err();
        assert!(malformed.to_string().contains("invalid plugin_api_version"));
    }

    #[tokio::test]
    async fn legacy_external_apps_skip_all_manifest_discovery() {
        let logger = crate::runner::engine::logging::TaskLogger::new(
            "legacy_manifest_probe_test",
            "legacy_manifest_probe_test",
        );
        let app = RegisteredApp {
            id: "legacy".to_string(),
            name: "Legacy external app".to_string(),
            executable_path: "missing-executable-for-legacy-test".to_string(),
            config_path: String::new(),
            plugin_api_version: None,
            allow_concurrent_tasks: false,
        };
        assert_eq!(discover_date_args(&logger, &app).await, (None, None, None));
    }

    #[tokio::test]
    async fn legacy_external_apps_skip_plugin_manifest_probe() {
        let app = RegisteredApp {
            id: "legacy".to_string(),
            name: "Legacy external app".to_string(),
            executable_path: "missing-executable-for-legacy-test".to_string(),
            config_path: String::new(),
            plugin_api_version: None,
            allow_concurrent_tasks: false,
        };
        assert!(validate_process_plugin_compatibility(
            &app,
            std::path::Path::new("missing-executable-for-legacy-test")
        )
        .await
        .is_ok());
    }

    #[test]
    fn action_config_overrides_registered_app_config_path() {
        let mut args = HashMap::from([("--config".to_string(), "task-specific.json".to_string())]);
        apply_registered_config_fallback(&mut args, "registered.json");
        assert_eq!(
            args.get("--config").map(String::as_str),
            Some("task-specific.json")
        );
    }

    #[test]
    fn registered_app_config_is_used_when_action_config_is_missing_or_empty() {
        let temp = tempfile::tempdir().unwrap();
        let registered = temp.path().join("registered.json");
        let expected = registered.to_string_lossy().into_owned();

        let mut missing = HashMap::new();
        apply_registered_config_fallback(&mut missing, &expected);
        assert_eq!(missing.get("--config"), Some(&expected));

        let mut empty = HashMap::from([("--config".to_string(), "  ".to_string())]);
        apply_registered_config_fallback(&mut empty, &expected);
        assert_eq!(empty.get("--config"), Some(&expected));
    }

    #[test]
    fn ignores_stale_explicit_date_mapping_when_manifest_does_not_declare_it() {
        let manifest = serde_json::json!({
            "arguments": [{"name": "--update-only", "arg_type": "boolean"}]
        });
        assert!(!manifest_argument_is_available(
            &manifest,
            "--start-date",
            &HashMap::new()
        ));
    }

    #[test]
    fn respects_manifest_dependencies_for_explicit_date_arguments() {
        let manifest = serde_json::json!({
            "arguments": [
                {
                    "name": "--start-date",
                    "arg_type": "string",
                    "depends_on": {"--task": ["6"]}
                }
            ]
        });
        let wrong_task = HashMap::from([("--task".to_string(), "1".to_string())]);
        let sat_figures = HashMap::from([("--task".to_string(), "6".to_string())]);

        assert!(!manifest_arg_dependencies_satisfied(
            &manifest,
            "--start-date",
            &wrong_task
        ));
        assert!(manifest_arg_dependencies_satisfied(
            &manifest,
            "--start-date",
            &sat_figures
        ));
    }

    #[test]
    fn multi_list_dependencies_match_any_selected_value() {
        let manifest = serde_json::json!({
            "arguments": [
                {"name": "--report", "arg_type": "multi_list"},
                {
                    "name": "--ticket-status",
                    "arg_type": "multi_list",
                    "depends_on": {"--report": ["tickets", "all"]}
                },
                {
                    "name": "--lead-status",
                    "arg_type": "multi_list",
                    "depends_on": {"--report": ["leads", "all"]}
                }
            ]
        });
        let both_reports = HashMap::from([
            ("--report".to_string(), "tickets,leads".to_string()),
            ("--ticket-status".to_string(), "Open".to_string()),
            ("--lead-status".to_string(), "New".to_string()),
        ]);
        assert!(manifest_arg_dependencies_satisfied(
            &manifest,
            "--ticket-status",
            &both_reports
        ));
        assert!(manifest_arg_dependencies_satisfied(
            &manifest,
            "--lead-status",
            &both_reports
        ));

        let calls_only = HashMap::from([("--report".to_string(), "calls".to_string())]);
        assert!(!manifest_arg_dependencies_satisfied(
            &manifest,
            "--ticket-status",
            &calls_only
        ));
        assert!(!manifest_arg_dependencies_satisfied(
            &manifest,
            "--lead-status",
            &calls_only
        ));
    }

    #[test]
    fn multi_list_dependency_matching_trims_whitespace_and_keeps_scalar_exact() {
        let manifest = serde_json::json!({
            "arguments": [
                {"name": "--report", "arg_type": "multi_list"},
                {"name": "--filter", "arg_type": "string", "depends_on": {"--report": ["tickets"]}}
            ]
        });
        let selected = HashMap::from([("--report".to_string(), "calls, tickets".to_string())]);
        assert!(manifest_arg_dependencies_satisfied(
            &manifest, "--filter", &selected
        ));

        let scalar_manifest = serde_json::json!({
            "arguments": [
                {"name": "--task", "arg_type": "string"},
                {"name": "--start-date", "arg_type": "date_var", "depends_on": {"--task": ["6"]}}
            ]
        });
        let task_six = HashMap::from([("--task".to_string(), "6,5".to_string())]);
        assert!(!manifest_arg_dependencies_satisfied(
            &scalar_manifest,
            "--start-date",
            &task_six
        ));
    }

    #[test]
    fn removes_configured_manifest_args_when_dependencies_are_not_satisfied() {
        let manifest = serde_json::json!({
            "arguments": [{
                "name": "--start-date",
                "arg_type": "date_var",
                "depends_on": {"--task": ["6"]}
            }]
        });

        let mut other_task = HashMap::from([
            ("--task".to_string(), "5".to_string()),
            ("--start-date".to_string(), "".to_string()),
        ]);
        remove_unavailable_manifest_args(&manifest, &mut other_task);
        assert!(!other_task.contains_key("--start-date"));

        let mut sat_figures = HashMap::from([
            ("--task".to_string(), "6".to_string()),
            ("--start-date".to_string(), "".to_string()),
        ]);
        remove_unavailable_manifest_args(&manifest, &mut sat_figures);
        assert_eq!(sat_figures.get("--start-date"), Some(&"".to_string()));
    }

    #[test]
    fn tasker_start_date_manifest_is_available_only_for_task_six() {
        let manifest = serde_json::json!({
            "arguments": [{
                "name": "--start-date",
                "arg_type": "date_var",
                "depends_on": {"--task": ["6"]}
            }]
        });
        let other_task = HashMap::from([("--task".to_string(), "5".to_string())]);
        let sat_figures = HashMap::from([("--task".to_string(), "6".to_string())]);

        assert!(!manifest_arg_dependencies_satisfied(
            &manifest,
            "--start-date",
            &other_task
        ));
        assert!(manifest_arg_dependencies_satisfied(
            &manifest,
            "--start-date",
            &sat_figures
        ));
    }

    #[test]
    fn rejects_inverted_explicit_iso_date_args_before_launch() {
        let args = HashMap::from([
            ("--start-date".to_string(), "2026-10-18".to_string()),
            ("--end-date".to_string(), "2026-10-17".to_string()),
        ]);
        let error = super::validate_explicit_date_range(&args).unwrap_err();
        assert!(error.to_string().contains("--start-date (2026-10-18)"));
        assert!(error.to_string().contains("--end-date (2026-10-17)"));
    }

    #[test]
    fn accepts_valid_or_non_iso_explicit_date_args() {
        let valid = HashMap::from([
            ("--start-date".to_string(), "2026-10-17".to_string()),
            ("--end-date".to_string(), "2026-10-18".to_string()),
        ]);
        assert!(super::validate_explicit_date_range(&valid).is_ok());

        let non_iso = HashMap::from([
            ("--start-date".to_string(), "yesterday".to_string()),
            ("--end-date".to_string(), "today".to_string()),
        ]);
        assert!(super::validate_explicit_date_range(&non_iso).is_ok());
    }

    #[test]
    fn discovers_start_and_end_date_arguments_declared_as_strings() {
        let manifest = serde_json::json!({
            "arguments": [
                {"name": "--start-date", "arg_type": "string"},
                {"name": "--end-date", "arg_type": "string"}
            ]
        });
        assert_eq!(
            date_args_from_manifest(&manifest),
            (
                Some("--start-date".to_string()),
                Some("--end-date".to_string())
            )
        );
    }

    #[test]
    fn discovers_standard_and_custom_date_var_names() {
        let manifest = serde_json::json!({
            "arguments": [
                {"name": "--report", "arg_type": "string"},
                {"name": "--from-date", "arg_type": "date_var"},
                {"name": "--to-date", "arg_type": "date_var"}
            ]
        });
        assert_eq!(
            date_args_from_manifest(&manifest),
            (
                Some("--from-date".to_string()),
                Some("--to-date".to_string())
            )
        );
    }

    #[test]
    fn ignores_ambiguous_and_non_date_arguments() {
        let manifest = serde_json::json!({
            "arguments": [
                {"name": "--date", "arg_type": "date_var"},
                {"name": "--range", "arg_type": "string"},
                {"name": "--report", "arg_type": "string"}
            ]
        });
        assert_eq!(date_args_from_manifest(&manifest), (None, None));
    }

    #[test]
    fn does_not_inject_date_flags_when_app_declares_none() {
        let mut args = HashMap::new();

        insert_period_args(&mut args, None, None, "2026-10-01", "2026-10-17");

        assert!(args.is_empty());
    }

    #[test]
    fn inserts_only_configured_or_discovered_date_flags() {
        let mut args = HashMap::new();

        insert_period_args(
            &mut args,
            Some("--from-date".to_string()),
            None,
            "2026-10-01",
            "2026-10-17",
        );

        assert_eq!(args.len(), 1);
        assert_eq!(
            args.get("--from-date").map(String::as_str),
            Some("2026-10-01")
        );
        assert!(!args.contains_key("--start-date"));
        assert!(!args.contains_key("--end-date"));
    }

    #[test]
    fn malformed_manifest_has_no_date_arguments() {
        assert_eq!(
            date_args_from_manifest(&serde_json::json!({})),
            (None, None)
        );
    }
}
