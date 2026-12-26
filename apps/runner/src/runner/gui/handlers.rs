#![allow(unused_imports)]
use super::forms::*;
use super::helpers::*;
use super::templates::*;
use super::HttpRequest;
use crate::runner::config::*;
use crate::runner::engine::*;
use anyhow::{Context, Result};
use jiff::{tz::TimeZone, Timestamp};
use std::collections::HashMap;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tracing::{error, info, warn};

static CRM_RECORD_CANCELLATIONS: std::sync::OnceLock<
    tokio::sync::Mutex<HashMap<String, tokio::sync::watch::Sender<bool>>>,
> = std::sync::OnceLock::new();
static CRM_RECORD_CANCELLATION_NOTIFY: std::sync::OnceLock<tokio::sync::Notify> =
    std::sync::OnceLock::new();
fn crm_record_cancellations(
) -> &'static tokio::sync::Mutex<HashMap<String, tokio::sync::watch::Sender<bool>>> {
    CRM_RECORD_CANCELLATIONS.get_or_init(|| tokio::sync::Mutex::new(HashMap::new()))
}
fn crm_record_cancellation_notify() -> &'static tokio::sync::Notify {
    CRM_RECORD_CANCELLATION_NOTIFY.get_or_init(tokio::sync::Notify::new)
}

async fn load_runner_config(handle: &RunnerHandle) -> Result<RunnerConfig> {
    crate::runner::engine::dispatcher::helpers::load_config(&handle.runner_config_path).await
}

const APP_MANIFEST_PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

fn manifest_plugin_api_version(manifest: &serde_json::Value) -> Option<u32> {
    manifest
        .get("plugin_api_version")
        .and_then(serde_json::Value::as_u64)
        .and_then(|version| u32::try_from(version).ok())
}

async fn detect_plugin_api_version(executable_path: &str) -> Option<u32> {
    if executable_path.trim().is_empty() {
        return None;
    }

    let executable = crate::runner::engine::validation::resolve_executable(executable_path);
    let mut command = tokio::process::Command::new(executable);
    crate::runner::engine::process::configure_hidden_console(command.as_std_mut());
    command
        .arg("--manifest")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);

    let output = tokio::time::timeout(APP_MANIFEST_PROBE_TIMEOUT, command.output())
        .await
        .ok()?
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let manifest = serde_json::from_slice::<serde_json::Value>(&output.stdout).ok()?;
    manifest_plugin_api_version(&manifest)
}

fn task_config_matches_readback(expected: &RunnerTask, saved: &RunnerTask) -> bool {
    fn comparable_task(task: &RunnerTask) -> Option<serde_json::Value> {
        let mut value = serde_json::to_value(task).ok()?;
        let object = value.as_object_mut()?;
        object.remove("last_run_at");
        object.remove("last_status");
        object.remove("next_run_at");

        if let Some(schedules) = object
            .get_mut("schedules")
            .and_then(serde_json::Value::as_array_mut)
        {
            for schedule in schedules {
                if let Some(schedule) = schedule.as_object_mut() {
                    schedule.remove("next_run_at");
                }
            }
        }

        Some(value)
    }

    match (comparable_task(expected), comparable_task(saved)) {
        (Some(expected), Some(saved)) => expected == saved,
        _ => false,
    }
}

pub(crate) async fn handle_dashboard(
    handle: &RunnerHandle,
    query: &HashMap<String, String>,
) -> Result<(u16, &'static str, String)> {
    let cfg = load_runner_config(handle).await?;
    let status = handle.status.lock().await.clone();
    Ok((
        200,
        "text/html; charset=utf-8",
        render_dashboard(&cfg, &status, query.get("toast").map(String::as_str)),
    ))
}

pub(crate) async fn handle_task_groups_page(
    handle: &RunnerHandle,
) -> Result<(u16, &'static str, String)> {
    let cfg = load_runner_config(handle).await?;
    Ok((
        200,
        "text/html; charset=utf-8",
        render_task_groups_page(&cfg),
    ))
}

pub(crate) async fn handle_task_group_create(
    handle: &RunnerHandle,
    values: &HashMap<String, String>,
) -> Result<(u16, &'static str, String)> {
    let name = values.get("name").map(|value| value.trim()).unwrap_or("");
    if name.is_empty() || name.len() > 100 {
        return Ok((
            400,
            "text/html; charset=utf-8",
            render_error_page(
                "Invalid group",
                "Group name is required and must be at most 100 characters.",
            ),
        ));
    }

    let cfg = load_runner_config(handle).await?;
    let mut task_ids = values
        .get("task_ids")
        .map(String::as_str)
        .unwrap_or("")
        .split(|character| {
            character == ',' || character == ';' || character == '\n' || character == '\r'
        })
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .collect::<Vec<_>>();
    task_ids.sort();
    task_ids.dedup();

    let unknown_ids = task_ids
        .iter()
        .filter(|id| !cfg.tasks.iter().any(|task| &task.id == *id))
        .cloned()
        .collect::<Vec<_>>();
    if !unknown_ids.is_empty() {
        return Ok((
            400,
            "text/html; charset=utf-8",
            render_error_page(
                "Unknown task IDs",
                &format!("These task IDs do not exist: {}", unknown_ids.join(", ")),
            ),
        ));
    }

    let mut filters = Vec::new();
    if let Some(value) = values
        .get("name_contains")
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
    {
        filters.push(TaskFilter::NameContains {
            value: value.to_string(),
        });
    }
    match values
        .get("enabled_filter")
        .map(String::as_str)
        .unwrap_or("any")
    {
        "enabled" => filters.push(TaskFilter::Enabled { value: true }),
        "disabled" => filters.push(TaskFilter::Enabled { value: false }),
        _ => {}
    }
    if values
        .get("last_failed")
        .is_some_and(|value| value == "on" || value == "true" || value == "1")
    {
        filters.push(TaskFilter::LastFailed);
    }

    if task_ids.is_empty() && filters.is_empty() {
        return Ok((
            400,
            "text/html; charset=utf-8",
            render_error_page(
                "Empty group",
                "Select at least one task ID or one filter condition.",
            ),
        ));
    }

    let group = TaskGroup {
        id: format!("group_{}", Timestamp::now().as_millisecond()),
        name: name.to_string(),
        task_ids,
        filters,
    };
    let group_id = group.id.clone();
    crate::runner::engine::dispatcher::helpers::modify_config(
        &handle.runner_config_path,
        move |cfg| {
            if cfg.task_groups.iter().any(|saved| saved.id == group.id) {
                anyhow::bail!("Task group '{}' already exists", group.id);
            }
            cfg.task_groups.push(group);
            Ok(())
        },
    )
    .await?;

    Ok((
        303,
        "text/html; charset=utf-8",
        format!(
            "<meta http-equiv='refresh' content='0; url=/groups?toast=Group%20saved'><!-- {} -->",
            escape_html(&group_id)
        ),
    ))
}

pub(crate) async fn handle_task_group_delete(
    handle: &RunnerHandle,
    group_id: &str,
) -> Result<(u16, &'static str, String)> {
    let id = group_id.to_string();
    let deleted = crate::runner::engine::dispatcher::helpers::modify_config(
        &handle.runner_config_path,
        move |cfg| {
            let previous_len = cfg.task_groups.len();
            cfg.task_groups.retain(|group| group.id != id);
            Ok(cfg.task_groups.len() != previous_len)
        },
    )
    .await?;
    if deleted {
        Ok((
            303,
            "text/html; charset=utf-8",
            "<meta http-equiv='refresh' content='0; url=/groups?toast=Group%20deleted'>"
                .to_string(),
        ))
    } else {
        Ok((
            404,
            "text/html; charset=utf-8",
            render_error_page("Group not found", group_id),
        ))
    }
}

pub(crate) async fn handle_task_group_preview(
    handle: &RunnerHandle,
    group_id: &str,
) -> Result<(u16, &'static str, String)> {
    let cfg = load_runner_config(handle).await?;
    if let Some(group) = cfg.task_groups.iter().find(|group| group.id == group_id) {
        Ok((
            200,
            "text/html; charset=utf-8",
            render_task_group_preview(&cfg, group),
        ))
    } else {
        Ok((
            404,
            "text/html; charset=utf-8",
            render_error_page("Group not found", group_id),
        ))
    }
}

pub(crate) async fn handle_task_group_run(
    handle: &RunnerHandle,
    group_id: &str,
) -> Result<(u16, &'static str, String)> {
    let cfg = load_runner_config(handle).await?;
    let Some(group) = cfg.task_groups.iter().find(|group| group.id == group_id) else {
        return Ok((
            404,
            "text/html; charset=utf-8",
            render_error_page("Group not found", group_id),
        ));
    };
    let task_ids = cfg
        .tasks
        .iter()
        .filter(|task| group.matches(task))
        .map(|task| task.id.clone())
        .collect::<Vec<_>>();
    if task_ids.is_empty() {
        return Ok((
            409,
            "text/html; charset=utf-8",
            render_error_page(
                "No matching tasks",
                "This group currently matches no tasks.",
            ),
        ));
    }

    let mut queued = 0usize;
    let mut errors = Vec::new();
    for task_id in task_ids {
        match crate::runner::engine::dispatcher::task_commands::run_task_by_id_confirmed(
            &handle.runner_config_path,
            &task_id,
            &handle.exec_tx,
            true,
        )
        .await
        {
            Ok(()) => queued += 1,
            Err(error) => errors.push(format!("{}: {}", task_id, error)),
        }
    }

    if errors.is_empty() {
        Ok((
            303,
            "text/html; charset=utf-8",
            format!(
                "<meta http-equiv='refresh' content='0; url=/groups?toast={}'>",
                urlencoding::encode(&format!("Queued {} tasks", queued))
            ),
        ))
    } else {
        Ok((
            409,
            "text/html; charset=utf-8",
            render_error_page(
                "Some tasks were not queued",
                &format!("Queued {} task(s). {}", queued, errors.join("; ")),
            ),
        ))
    }
}

pub(crate) async fn handle_status_api(
    handle: &RunnerHandle,
) -> Result<(u16, &'static str, String)> {
    let status = handle.status.lock().await.clone();
    let body = serde_json::to_string_pretty(&status)?;
    Ok((200, "application/json", body))
}

pub(crate) async fn handle_tasks_api(handle: &RunnerHandle) -> Result<(u16, &'static str, String)> {
    let cfg = load_runner_config(handle).await?;
    let body = serde_json::to_string_pretty(&cfg.tasks)?;
    Ok((200, "application/json", body))
}

pub(crate) async fn handle_new_task_page(
    handle: &RunnerHandle,
) -> Result<(u16, &'static str, String)> {
    let cfg = load_runner_config(handle).await?;
    let html = render_task_form(
        &cfg.working_hours_profiles,
        "Create Task",
        "/create",
        "Create",
        None,
        None,
    );
    Ok((200, "text/html; charset=utf-8", html))
}

pub(crate) async fn handle_edit_task_page(
    handle: &RunnerHandle,
    task_id: &str,
) -> Result<(u16, &'static str, String)> {
    let cfg = load_runner_config(handle).await?;
    if let Some(task) = cfg.tasks.iter().find(|t| t.id == task_id) {
        let action = format!("/update/{}", escape_html(task_id));
        let html = render_task_form(
            &cfg.working_hours_profiles,
            "Edit Task",
            &action,
            "Update",
            Some(task),
            None,
        );
        return Ok((200, "text/html; charset=utf-8", html));
    }
    Ok((
        404,
        "text/html; charset=utf-8",
        render_error_page("Task not found", task_id),
    ))
}

pub(crate) async fn handle_create_task(
    handle: &RunnerHandle,
    values: &HashMap<String, String>,
) -> Result<(u16, &'static str, String)> {
    let cfg = load_runner_config(handle).await?;
    let task = build_task_from_values(values, None, &cfg.working_hours_profiles)?;

    create_task(&handle.runner_config_path, task).await?;
    Ok((
        200,
        "text/html; charset=utf-8",
        render_redirect_to_dashboard("Task created"),
    ))
}

pub(crate) async fn handle_update_task(
    handle: &RunnerHandle,
    task_id: &str,
    values: &HashMap<String, String>,
) -> Result<(u16, &'static str, String)> {
    let cfg = load_runner_config(handle).await?;
    let task = build_task_from_values(
        values,
        Some(task_id.to_string()),
        &cfg.working_hours_profiles,
    )?;
    let mut expected_task = task.clone();
    crate::runner::config::normalize_and_validate_task(&mut expected_task, &cfg)?;

    let mut submitted_fields: Vec<&str> = values.keys().map(String::as_str).collect();
    submitted_fields.sort_unstable();
    info!(
        task_id = %task_id,
        submitted_fields = ?submitted_fields,
        expected_enabled = task.enabled,
        expected_timeout_seconds = task.timeout_seconds,
        expected_schedule_count = task.schedules.len(),
        expected_step_count = task.steps.len(),
        expected_post_run_step_count = task.post_run_steps.len(),
        "Task update validated; saving configuration"
    );

    update_task(&handle.runner_config_path, task_id, task).await?;

    let saved_cfg = match load_runner_config(handle).await {
        Ok(cfg) => cfg,
        Err(error) => {
            error!(
                task_id = %task_id,
                error = %error,
                "Failed to read back task configuration after update"
            );
            return Ok((
                500,
                "text/html; charset=utf-8",
                render_error_page(
                    "Save verification failed",
                    "Could not reload the saved task configuration.",
                ),
            ));
        }
    };
    let Some(saved_task) = saved_cfg.tasks.iter().find(|saved| saved.id == task_id) else {
        error!(
            task_id = %task_id,
            "Task configuration missing after successful update"
        );
        return Ok((
            500,
            "text/html; charset=utf-8",
            render_error_page(
                "Save verification failed",
                "The task was missing after saving.",
            ),
        ));
    };

    if !task_config_matches_readback(&expected_task, saved_task) {
        error!(
            task_id = %task_id,
            "Saved task configuration does not match the submitted editable fields"
        );
        return Ok((
            500,
            "text/html; charset=utf-8",
            render_error_page(
                "Save verification failed",
                "Saved settings did not match. Reload the task and try again.",
            ),
        ));
    }

    info!(
        task_id = %task_id,
        readback_matches_editable_fields = true,
        "Task configuration read-back completed"
    );

    Ok((
        200,
        "text/html; charset=utf-8",
        render_redirect_to_dashboard("Task updated"),
    ))
}

pub(crate) async fn handle_delete_task(
    handle: &RunnerHandle,
    task_id: &str,
) -> Result<(u16, &'static str, String)> {
    delete_task(&handle.runner_config_path, task_id).await?;
    Ok((
        200,
        "text/html; charset=utf-8",
        render_redirect_to_dashboard("Task deleted"),
    ))
}

pub(crate) async fn handle_run_task(
    handle: &RunnerHandle,
    task_id: &str,
) -> Result<(u16, &'static str, String)> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    if handle
        .command_tx
        .send(RunnerCommand::RunTaskNowWithReply {
            task_id: task_id.to_string(),
            is_manual: true,
            reply: tx,
        })
        .await
        .is_err()
    {
        return Ok((
            500,
            "text/html; charset=utf-8",
            render_error_page("Error", "Scheduler channel closed."),
        ));
    }

    match rx.await {
        Ok(Ok(())) => Ok((
            200,
            "text/html; charset=utf-8",
            render_redirect_to_dashboard(&format!("Triggered task {}", escape_html(task_id))),
        )),
        Ok(Err(error)) => Ok((
            409,
            "text/html; charset=utf-8",
            render_error_page("Task not triggered", &error),
        )),
        Err(_) => Ok((
            500,
            "text/html; charset=utf-8",
            render_error_page("Error", "Scheduler did not confirm the task request."),
        )),
    }
}

pub(crate) async fn handle_enable_task(
    handle: &RunnerHandle,
    task_id: &str,
    enabled: bool,
) -> Result<(u16, &'static str, String)> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    if handle
        .command_tx
        .send(RunnerCommand::SetTaskEnabled {
            task_id: task_id.to_string(),
            enabled,
            reply: tx,
        })
        .await
        .is_err()
    {
        return Ok((
            500,
            "text/html; charset=utf-8",
            render_error_page("Error", "Scheduler channel closed."),
        ));
    }
    match rx.await {
        Ok(Ok(_)) => Ok((
            200,
            "text/html; charset=utf-8",
            render_redirect_to_dashboard(if enabled {
                "Task enabled"
            } else {
                "Task disabled"
            }),
        )),
        _ => Ok((
            500,
            "text/html; charset=utf-8",
            render_error_page("Error", "Failed to toggle task."),
        )),
    }
}

pub(crate) async fn handle_wh_page(handle: &RunnerHandle) -> Result<(u16, &'static str, String)> {
    let cfg = load_runner_config(handle).await?;
    Ok((
        200,
        "text/html; charset=utf-8",
        render_wh_page(&cfg.working_hours_profiles),
    ))
}

pub(crate) async fn handle_wh_new_page(
    _handle: &RunnerHandle,
) -> Result<(u16, &'static str, String)> {
    Ok((200, "text/html; charset=utf-8", render_wh_edit_page(None)))
}

pub(crate) async fn handle_wh_edit_page(
    handle: &RunnerHandle,
    id: &str,
) -> Result<(u16, &'static str, String)> {
    let cfg = load_runner_config(handle).await?;
    if let Some(profile) = cfg.working_hours_profiles.iter().find(|p| p.id == id) {
        Ok((
            200,
            "text/html; charset=utf-8",
            render_wh_edit_page(Some(profile)),
        ))
    } else {
        Ok((
            404,
            "text/html; charset=utf-8",
            render_error_page("Not Found", "Profile not found"),
        ))
    }
}

pub(crate) async fn handle_wh_create(
    handle: &RunnerHandle,
    values: &HashMap<String, String>,
) -> Result<(u16, &'static str, String)> {
    let mut id = values.get("id").unwrap_or(&"".to_string()).clone();
    if id.is_empty() {
        id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
            .to_string();
    }
    let name = values.get("name").unwrap_or(&"".to_string()).clone();
    let mut days = HashMap::new();
    for day in &[
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ] {
        let start = values
            .get(&format!("{}_start", day))
            .unwrap_or(&"".to_string())
            .clone();
        let end = values
            .get(&format!("{}_end", day))
            .unwrap_or(&"".to_string())
            .clone();
        if !start.is_empty() && !end.is_empty() {
            days.insert(day.to_string(), WorkingHours { start, end });
        }
    }
    let profile = WorkingHoursProfile { id, name, days };
    let (tx, rx) = tokio::sync::oneshot::channel();
    if handle
        .command_tx
        .send(RunnerCommand::CreateWorkingHoursProfile { profile, reply: tx })
        .await
        .is_err()
    {
        return Ok((
            500,
            "text/html; charset=utf-8",
            render_error_page("Error", "Scheduler channel closed."),
        ));
    }
    match rx.await {
        Ok(Ok(_)) => Ok((
            303,
            "text/html; charset=utf-8",
            "<meta http-equiv=\"refresh\" content=\"0; url=/working-hours\">".to_string(),
        )),
        _ => Ok((
            500,
            "text/html; charset=utf-8",
            render_error_page("Error", "Failed to create profile."),
        )),
    }
}

pub(crate) async fn handle_wh_update(
    handle: &RunnerHandle,
    _id: &str,
    values: &HashMap<String, String>,
) -> Result<(u16, &'static str, String)> {
    let mut id = values.get("id").unwrap_or(&"".to_string()).clone();
    if id.is_empty() {
        id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
            .to_string();
    }
    let name = values.get("name").unwrap_or(&"".to_string()).clone();
    let mut days = HashMap::new();
    for day in &[
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ] {
        let start = values
            .get(&format!("{}_start", day))
            .unwrap_or(&"".to_string())
            .clone();
        let end = values
            .get(&format!("{}_end", day))
            .unwrap_or(&"".to_string())
            .clone();
        if !start.is_empty() && !end.is_empty() {
            days.insert(day.to_string(), WorkingHours { start, end });
        }
    }
    let profile = WorkingHoursProfile { id, name, days };
    let (tx, rx) = tokio::sync::oneshot::channel();
    if handle
        .command_tx
        .send(RunnerCommand::UpdateWorkingHoursProfile { profile, reply: tx })
        .await
        .is_err()
    {
        return Ok((
            500,
            "text/html; charset=utf-8",
            render_error_page("Error", "Scheduler channel closed."),
        ));
    }
    match rx.await {
        Ok(Ok(_)) => Ok((
            303,
            "text/html; charset=utf-8",
            "<meta http-equiv=\"refresh\" content=\"0; url=/working-hours\">".to_string(),
        )),
        _ => Ok((
            500,
            "text/html; charset=utf-8",
            render_error_page("Error", "Failed to update profile."),
        )),
    }
}

pub(crate) async fn handle_wh_delete(
    handle: &RunnerHandle,
    id: &str,
) -> Result<(u16, &'static str, String)> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    if handle
        .command_tx
        .send(RunnerCommand::DeleteWorkingHoursProfile {
            profile_id: id.to_string(),
            reply: tx,
        })
        .await
        .is_err()
    {
        return Ok((
            500,
            "text/html; charset=utf-8",
            render_error_page("Error", "Scheduler channel closed."),
        ));
    }
    match rx.await {
        Ok(Ok(_)) => Ok((
            303,
            "text/html; charset=utf-8",
            "<meta http-equiv=\"refresh\" content=\"0; url=/working-hours\">".to_string(),
        )),
        _ => Ok((
            500,
            "text/html; charset=utf-8",
            render_error_page("Error", "Failed to delete profile."),
        )),
    }
}

pub(crate) async fn handle_apps_page(handle: &RunnerHandle) -> Result<(u16, &'static str, String)> {
    let cfg = load_runner_config(handle).await?;
    Ok((
        200,
        "text/html; charset=utf-8",
        render_apps_page(&cfg.registered_apps),
    ))
}

fn is_wxcc_handler_app(app: &RegisteredApp) -> bool {
    std::path::Path::new(&app.executable_path)
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|name| {
            name.eq_ignore_ascii_case("wxcc_handler.exe")
                || name.eq_ignore_ascii_case("wxcc_handler")
        })
}

pub(crate) async fn handle_wxcc_login(
    handle: &RunnerHandle,
    app_id: &str,
) -> Result<(u16, &'static str, String)> {
    let app_id = urlencoding::decode(app_id)
        .map(|value| value.into_owned())
        .unwrap_or_else(|_| app_id.to_string());
    let cfg = load_runner_config(handle).await?;
    let Some(app) = cfg.registered_apps.iter().find(|app| app.id == app_id) else {
        return Ok((
            404,
            "text/html; charset=utf-8",
            render_error_page("App not found", &app_id),
        ));
    };
    if !is_wxcc_handler_app(app) {
        return Ok((
            400,
            "text/html; charset=utf-8",
            render_error_page(
                "Unsupported app action",
                "Login is only available for WXCC Handler.",
            ),
        ));
    }

    let executable = crate::runner::engine::validation::resolve_executable(&app.executable_path);
    let mut command = tokio::process::Command::new(&executable);
    crate::runner::engine::process::configure_hidden_console(command.as_std_mut());
    if !app.config_path.trim().is_empty() {
        command.arg("--config").arg(&app.config_path);
    }
    command
        .args(["auth", "login"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);

    let child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            return Ok((
                500,
                "text/html; charset=utf-8",
                render_error_page(
                    "WXCC login failed",
                    &format!("Could not start WXCC Handler: {error}"),
                ),
            ))
        }
    };
    match tokio::time::timeout(std::time::Duration::from_secs(210), child.wait_with_output()).await {
        Ok(Ok(output)) if output.status.success() => Ok((200, "text/html; charset=utf-8", render_redirect_to_dashboard("WXCC authorization completed"))),
        Ok(Ok(output)) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stdout = String::from_utf8_lossy(&output.stdout);
            let details = if stderr.trim().is_empty() { stdout.trim() } else { stderr.trim() };
            Ok((500, "text/html; charset=utf-8", render_error_page("WXCC login failed", details)))
        }
        Ok(Err(error)) => Ok((500, "text/html; charset=utf-8", render_error_page("WXCC login failed", &format!("Failed while waiting for WXCC Handler: {error}")))),
        Err(_) => Ok((504, "text/html; charset=utf-8", render_error_page("WXCC login timed out", "No OAuth callback was received within 210 seconds. Check the configured Webex redirect URI and try again."))),
    }
}

pub(crate) async fn handle_app_edit_page(
    handle: &RunnerHandle,
    app_id: &str,
) -> Result<(u16, &'static str, String)> {
    let cfg = load_runner_config(handle).await?;
    if let Some(app) = cfg.registered_apps.iter().find(|a| a.id == app_id) {
        return Ok((200, "text/html; charset=utf-8", render_app_edit_page(app)));
    }
    Ok((
        404,
        "text/html; charset=utf-8",
        render_error_page("App not found", app_id),
    ))
}

pub(crate) async fn handle_run_all(handle: &RunnerHandle) -> Result<(u16, &'static str, String)> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    if handle
        .command_tx
        .send(RunnerCommand::RunAllNowWithReply {
            is_manual: true,
            reply: tx,
        })
        .await
        .is_err()
    {
        return Ok((
            500,
            "text/html; charset=utf-8",
            render_error_page("Error", "Scheduler channel closed."),
        ));
    }

    match rx.await {
        Ok(Ok(())) => Ok((
            200,
            "text/html; charset=utf-8",
            render_redirect_to_dashboard("Run-all triggered"),
        )),
        Ok(Err(error)) => Ok((
            500,
            "text/html; charset=utf-8",
            render_error_page("Run-all failed", &error),
        )),
        Err(_) => Ok((
            500,
            "text/html; charset=utf-8",
            render_error_page("Error", "Scheduler did not confirm the run-all request."),
        )),
    }
}

pub(crate) async fn handle_apps_create(
    handle: &RunnerHandle,
    values: &HashMap<String, String>,
) -> Result<(u16, &'static str, String)> {
    let executable_path = values
        .get("executable_path")
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let plugin_api_version = detect_plugin_api_version(&executable_path).await;

    let app = crate::runner::config::RegisteredApp {
        id: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
            .to_string(),
        name: values
            .get("name")
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|| "New App".to_string()),
        executable_path,
        config_path: values
            .get("config_path")
            .map(|s| s.trim().to_string())
            .unwrap_or_default(),
        plugin_api_version,

        allow_concurrent_tasks: crate::runner::gui::forms::parse_checkbox(
            values,
            "allow_concurrent_tasks",
        ),
    };

    let (tx, rx) = tokio::sync::oneshot::channel();
    if handle
        .command_tx
        .send(RunnerCommand::CreateRegisteredApp { app, reply: tx })
        .await
        .is_err()
    {
        return Ok((
            500,
            "text/html; charset=utf-8",
            render_error_page("Error", "Scheduler channel closed."),
        ));
    }
    match rx.await {
        Ok(Ok(_)) => Ok((
            200,
            "text/html; charset=utf-8",
            render_redirect_to_dashboard("App registered"),
        )),
        _ => Ok((
            500,
            "text/html; charset=utf-8",
            render_error_page("Error", "Failed to register app."),
        )),
    }
}

pub(crate) async fn handle_apps_update(
    handle: &RunnerHandle,
    app_id: &str,
    values: &HashMap<String, String>,
) -> Result<(u16, &'static str, String)> {
    let decoded_app_id = urlencoding::decode(app_id)
        .map(|c| c.into_owned())
        .unwrap_or_else(|_| app_id.to_string());
    let cfg = load_runner_config(handle).await?;
    let existing = cfg
        .registered_apps
        .iter()
        .find(|registered| registered.id == decoded_app_id);
    let executable_path = values
        .get("executable_path")
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let detected_version = detect_plugin_api_version(&executable_path).await;
    let plugin_api_version = detected_version.or_else(|| {
        existing
            .filter(|registered| registered.executable_path == executable_path)
            .and_then(|registered| registered.plugin_api_version)
    });

    let app = crate::runner::config::RegisteredApp {
        id: decoded_app_id.clone(),
        name: values
            .get("name")
            .map(|s| s.trim().to_string())
            .unwrap_or_default(),
        executable_path,
        config_path: values
            .get("config_path")
            .map(|s| s.trim().to_string())
            .unwrap_or_default(),
        plugin_api_version,

        allow_concurrent_tasks: crate::runner::gui::forms::parse_checkbox(
            values,
            "allow_concurrent_tasks",
        ),
    };

    let (tx, rx) = tokio::sync::oneshot::channel();
    if handle
        .command_tx
        .send(RunnerCommand::UpdateRegisteredApp { app, reply: tx })
        .await
        .is_err()
    {
        return Ok((
            500,
            "text/html; charset=utf-8",
            render_error_page("Error", "Scheduler channel closed."),
        ));
    }
    match rx.await {
        Ok(Ok(_)) => Ok((
            200,
            "text/html; charset=utf-8",
            render_redirect_to_dashboard("App updated"),
        )),
        _ => Ok((
            500,
            "text/html; charset=utf-8",
            render_error_page("Error", "Failed to update app."),
        )),
    }
}

pub(crate) async fn handle_apps_delete(
    handle: &RunnerHandle,
    app_id: &str,
) -> Result<(u16, &'static str, String)> {
    let decoded_app_id = urlencoding::decode(app_id)
        .map(|c| c.into_owned())
        .unwrap_or_else(|_| app_id.to_string());

    let (tx, rx) = tokio::sync::oneshot::channel();
    if handle
        .command_tx
        .send(RunnerCommand::DeleteRegisteredApp {
            app_id: decoded_app_id,
            reply: tx,
        })
        .await
        .is_err()
    {
        return Ok((
            500,
            "text/html; charset=utf-8",
            render_error_page("Error", "Scheduler channel closed."),
        ));
    }
    match rx.await {
        Ok(Ok(_)) => Ok((
            200,
            "text/html; charset=utf-8",
            render_redirect_to_dashboard("App deleted"),
        )),
        _ => Ok((
            500,
            "text/html; charset=utf-8",
            render_error_page("Error", "Failed to delete app."),
        )),
    }
}

fn is_yasweb_backend_app(app: &RegisteredApp) -> bool {
    let executable_name = std::path::Path::new(&app.executable_path)
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or_default();
    app.id.eq_ignore_ascii_case("yasweb")
        || app.name.to_ascii_lowercase().contains("yasweb")
        || executable_name.eq_ignore_ascii_case("yasweb")
        || executable_name.eq_ignore_ascii_case("yasweb.exe")
}

fn is_crm_backend_app(app: &RegisteredApp) -> bool {
    let executable_name = std::path::Path::new(&app.executable_path)
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or_default();
    app.id.eq_ignore_ascii_case("crm")
        || app.name.eq_ignore_ascii_case("CRM One-Shot Fetcher")
        || executable_name.eq_ignore_ascii_case("crm")
        || executable_name.eq_ignore_ascii_case("crm.exe")
}

pub(crate) async fn handle_api_crm_users(
    handle: &RunnerHandle,
) -> Result<(u16, &'static str, String)> {
    let cfg = load_runner_config(handle).await?;
    let Some(app) = cfg
        .registered_apps
        .iter()
        .find(|app| is_crm_backend_app(app))
    else {
        return Ok((404, "application/json", serde_json::json!({
            "success": false,
            "error": {"code": "crm_backend_not_registered", "message": "Register crm.exe in Runner Applications first."}
        }).to_string()));
    };
    if app.executable_path.trim().is_empty() {
        return Ok((400, "application/json", serde_json::json!({
            "success": false,
            "error": {"code": "crm_executable_missing", "message": "The registered CRM executable path is empty."}
        }).to_string()));
    }

    let executable = crate::runner::engine::validation::resolve_executable(&app.executable_path);
    let config_path = if app.config_path.trim().is_empty() {
        None
    } else {
        Some(crate::runner::engine::validation::resolve_relative_to_exe_dir(&app.config_path))
    };
    static REQUEST_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let request_id = format!(
        "runner-crm-{}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        REQUEST_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let request = crm_tool::process_contract::ProcessRequest {
        protocol_version: crm_tool::process_contract::PROCESS_PROTOCOL_VERSION,
        request_id,
        operation: "crm-users-list".to_string(),
        payload: serde_json::json!({}),
    };

    let operation = "crm-users-list";
    let operation_started = std::time::Instant::now();
    super::routes::write_crm_manager_log(serde_json::json!({
        "event": "backend_operation_started",
        "operation": operation,
        "executable": executable.file_name().and_then(|name| name.to_str()).unwrap_or("crm.exe")
    }))
    .await;
    let response = match crate::runner::engine::backend_process::run_backend_process(
        &executable,
        &request,
        std::time::Duration::from_secs(180),
        config_path.as_deref(),
    )
    .await
    {
        Ok(response) => response,
        Err(error) => {
            if error.code == "backend_cancelled" {
                return Ok((409, "application/json", serde_json::json!({"success": false, "error": {"code": "backend_cancelled", "message": "CRM query was cancelled"}}).to_string()));
            }
            let status = if error.code == "backend_timeout" {
                504
            } else {
                502
            };
            super::routes::write_crm_manager_log(serde_json::json!({
                "event": "backend_operation_failed",
                "operation": operation,
                "duration_ms": operation_started.elapsed().as_millis(),
                "error_code": error.code,
                "outcome_unknown": error.outcome_unknown
            }))
            .await;
            return Ok((
                status,
                "application/json",
                serde_json::json!({
                    "success": false,
                    "outcome_unknown": error.outcome_unknown,
                    "error": {"code": error.code, "message": error.message}
                })
                .to_string(),
            ));
        }
    };
    if !response.ok {
        let code = response
            .error
            .as_ref()
            .map(|error| error.code.as_str())
            .unwrap_or("backend_operation_failed");
        super::routes::write_crm_manager_log(serde_json::json!({
            "event": "backend_operation_failed",
            "operation": operation,
            "duration_ms": operation_started.elapsed().as_millis(),
            "error_code": code
        }))
        .await;
    } else {
        let result_count = response.data.as_ref().and_then(|data| {
            data.as_array()
                .or_else(|| data.get("users").and_then(serde_json::Value::as_array))
                .map(Vec::len)
        });
        super::routes::write_crm_manager_log(serde_json::json!({
            "event": "backend_operation_completed",
            "operation": operation,
            "duration_ms": operation_started.elapsed().as_millis(),
            "result_count": result_count
        }))
        .await;
    }

    if !response.ok {
        let error = response
            .error
            .unwrap_or(crm_tool::process_contract::ProcessError {
                code: "backend_operation_failed".to_string(),
                message: "CRM backend operation failed".to_string(),
                http_status: None,
                tracking_id: None,
            });
        return Ok((
            502,
            "application/json",
            serde_json::json!({
                "success": false,
                "outcome_unknown": false,
                "error": {"code": error.code, "message": error.message}
            })
            .to_string(),
        ));
    }

    let data = response.data.unwrap_or_else(|| serde_json::json!({}));
    Ok((
        200,
        "application/json",
        serde_json::json!({
            "success": true,
            "data": data
        })
        .to_string(),
    ))
}

pub(crate) async fn handle_api_crm_logs(
    handle: &RunnerHandle,
) -> Result<(u16, &'static str, String)> {
    let mut paths = Vec::new();
    if let Ok(directory) = crm_tool::utils::executable_dir() {
        paths.push(("runner", directory.join("logs").join("crm_manager.log")));
        paths.push(("runner", directory.join("logs").join("runner_api.log")));
    }
    if let Ok(config) = load_runner_config(handle).await {
        if let Some(app) = config
            .registered_apps
            .iter()
            .find(|app| is_crm_backend_app(app))
        {
            let executable =
                crate::runner::engine::validation::resolve_executable(&app.executable_path);
            if let Some(directory) = executable.parent() {
                paths.push(("crm", directory.join("logs").join("crm_api.log")));
            }
        }
        if let Some(app) = config
            .registered_apps
            .iter()
            .find(|app| is_wxcc_backend_app(app))
        {
            let executable =
                crate::runner::engine::validation::resolve_executable(&app.executable_path);
            if let Some(directory) = executable.parent() {
                paths.push((
                    "wxcc_handler",
                    directory.join("logs").join("wxcc_handler_api.log"),
                ));
            }
        }
        if let Some(app) = config
            .registered_apps
            .iter()
            .find(|app| is_yasweb_backend_app(app))
        {
            let executable =
                crate::runner::engine::validation::resolve_executable(&app.executable_path);
            if let Some(directory) = executable.parent() {
                paths.push(("yasweb", directory.join("logs").join("yasweb_api.log")));
            }
        }
    }
    let mut events = Vec::new();
    for (source, path) in paths {
        let Ok(contents) = tokio::fs::read_to_string(path).await else {
            continue;
        };
        for line in contents.lines().rev().take(500) {
            let Ok(mut event) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            if let Some(object) = event.as_object_mut() {
                object.insert(
                    "source".to_string(),
                    serde_json::Value::String(source.to_string()),
                );
            }
            super::routes::redact_crm_manager_log_value(&mut event);
            events.push(event);
        }
    }
    events.reverse();
    if events.len() > 500 {
        let excess = events.len() - 500;
        events.drain(..excess);
    }
    Ok((
        200,
        "application/json",
        serde_json::json!({"success": true, "data": events}).to_string(),
    ))
}

pub(crate) async fn handle_api_crm_records(
    handle: &RunnerHandle,
    record_type: &str,
    query: &HashMap<String, String>,
) -> Result<(u16, &'static str, String)> {
    let split = |key: &str| {
        query
            .get(key)
            .map(|v| {
                v.split(',')
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };
    let payload = if record_type == "calls" {
        serde_json::json!({
            "from_date": query.get("from_date").cloned().unwrap_or_default(),
            "to_date": query.get("to_date").cloned().unwrap_or_default(),
            "branch_ids": split("branch_ids"),
            "statuses": split("statuses")
        })
    } else {
        serde_json::json!({
            "from_date": query.get("from_date").cloned().unwrap_or_default(),
            "to_date": query.get("to_date").cloned().unwrap_or_default(),
            "branch_ids": split("branch_ids"),
            "status_ids": split("status_ids")
        })
    };
    let request_id = query.get("request_id").cloned().unwrap_or_default();
    handle_api_crm_operation(
        handle,
        &format!("crm-{}-list", record_type),
        payload,
        request_id,
        std::time::Duration::from_secs(900),
    )
    .await
}

pub(crate) async fn handle_api_crm_records_cancel(
    request_id: &str,
) -> Result<(u16, &'static str, String)> {
    if request_id.trim().is_empty() || request_id.len() > 128 {
        return Ok((400, "application/json", serde_json::json!({"success": false, "error": {"code": "invalid_request_id", "message": "Invalid CRM request ID."}}).to_string()));
    }
    let sender = crm_record_cancellations()
        .lock()
        .await
        .get(request_id)
        .cloned();
    if let Some(sender) = sender {
        let _ = sender.send(true);
        loop {
            let notified = crm_record_cancellation_notify().notified();
            if !crm_record_cancellations()
                .lock()
                .await
                .contains_key(request_id)
            {
                break;
            }
            notified.await;
        }
    }
    Ok((
        200,
        "application/json",
        serde_json::json!({"success": true, "cancelled": true}).to_string(),
    ))
}

const CRM_MANAGER_CACHE_TTL_SECONDS: u64 = 48 * 60 * 60;
static CRM_MANAGER_CACHE_FILE_LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> =
    std::sync::OnceLock::new();
static CRM_MANAGER_CACHE_GROUP_LOCKS: std::sync::OnceLock<
    tokio::sync::Mutex<HashMap<String, std::sync::Arc<tokio::sync::Mutex<()>>>>,
> = std::sync::OnceLock::new();

fn crm_manager_cache_path(handle: &RunnerHandle) -> std::path::PathBuf {
    std::path::Path::new(&handle.runner_config_path)
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("crm-manager-cache.json")
}

async fn crm_manager_cache_group_lock(group: &str) -> std::sync::Arc<tokio::sync::Mutex<()>> {
    let locks =
        CRM_MANAGER_CACHE_GROUP_LOCKS.get_or_init(|| tokio::sync::Mutex::new(HashMap::new()));
    let mut locks = locks.lock().await;
    locks
        .entry(group.to_string())
        .or_insert_with(|| std::sync::Arc::new(tokio::sync::Mutex::new(())))
        .clone()
}

fn crm_manager_cache_group(operation: &str) -> Option<&'static str> {
    match operation {
        "crm-master-menus-list" => Some("master-menus"),
        "crm-assignment-rules-list" => Some("assignment-rules"),
        "crm-call-event-options" => Some("call-event-options"),
        _ => None,
    }
}

async fn read_crm_manager_cache(path: &std::path::Path) -> serde_json::Value {
    match tokio::fs::read(path).await {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| serde_json::json!({"version": 1, "groups": {}})),
        Err(_) => serde_json::json!({"version": 1, "groups": {}}),
    }
}

fn crm_manager_cache_entry_is_fresh(fetched_at: u64, now: u64) -> bool {
    now.saturating_sub(fetched_at) <= CRM_MANAGER_CACHE_TTL_SECONDS
}

async fn cached_crm_manager_response(path: &std::path::Path, group: &str) -> Option<String> {
    let cache = read_crm_manager_cache(path).await;
    let entry = cache.get("groups")?.get(group)?;
    let fetched_at = entry.get("fetched_at")?.as_u64()?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    if !crm_manager_cache_entry_is_fresh(fetched_at, now) {
        return None;
    }
    serde_json::to_string(entry.get("response")?).ok()
}

async fn store_crm_manager_response(
    path: &std::path::Path,
    group: &str,
    response: &str,
) -> Result<()> {
    let _file_guard = CRM_MANAGER_CACHE_FILE_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let mut cache = read_crm_manager_cache(path).await;
    if !cache
        .get("groups")
        .is_some_and(serde_json::Value::is_object)
    {
        cache["groups"] = serde_json::json!({});
    }
    let fetched_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    cache["version"] = serde_json::json!(1);
    let response_value = serde_json::from_str::<serde_json::Value>(response)
        .context("CRM Manager cache response was not valid JSON")?;
    cache["groups"][group] = serde_json::json!({
        "fetched_at": fetched_at,
        "response": response_value
    });
    let parent = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    tokio::fs::create_dir_all(parent).await?;
    let temporary = path.with_extension(format!("json.{}.tmp", std::process::id()));
    tokio::fs::write(&temporary, serde_json::to_vec_pretty(&cache)?).await?;
    tokio::fs::rename(&temporary, path).await?;
    Ok(())
}

pub(crate) async fn handle_api_crm_cache_clear(
    handle: &RunnerHandle,
    payload: serde_json::Value,
) -> Result<(u16, &'static str, String)> {
    let requested = payload
        .get("groups")
        .and_then(serde_json::Value::as_array)
        .map(|groups| {
            groups
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_owned)
                .collect::<std::collections::HashSet<_>>()
        })
        .unwrap_or_default();
    let clear_all = requested.is_empty();
    let mut lock_groups = if clear_all {
        vec![
            "master-menus".to_string(),
            "assignment-rules".to_string(),
            "call-event-options".to_string(),
        ]
    } else {
        requested.iter().cloned().collect::<Vec<_>>()
    };
    lock_groups.sort();
    let mut group_guards = Vec::new();
    for group in &lock_groups {
        let group_lock = crm_manager_cache_group_lock(group).await;
        group_guards.push(group_lock.lock_owned().await);
    }

    let path = crm_manager_cache_path(handle);
    let _file_guard = CRM_MANAGER_CACHE_FILE_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let mut cache = read_crm_manager_cache(&path).await;
    let cleared = clear_crm_manager_cache_groups(&mut cache, &requested, clear_all);
    if path.exists() {
        let temporary = path.with_extension(format!("json.{}.tmp", std::process::id()));
        tokio::fs::write(&temporary, serde_json::to_vec_pretty(&cache)?).await?;
        tokio::fs::rename(&temporary, &path).await?;
    }
    drop(group_guards);
    Ok((
        200,
        "application/json",
        serde_json::json!({
            "success": true,
            "data": {"cleared": cleared, "all": clear_all}
        })
        .to_string(),
    ))
}

async fn invalidate_crm_manager_cache_group(handle: &RunnerHandle, group: &str) -> Result<()> {
    let group_lock = crm_manager_cache_group_lock(group).await;
    let _group_guard = group_lock.lock().await;
    let path = crm_manager_cache_path(handle);
    let _file_guard = CRM_MANAGER_CACHE_FILE_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let mut cache = read_crm_manager_cache(&path).await;
    let removed = cache
        .get_mut("groups")
        .and_then(serde_json::Value::as_object_mut)
        .is_some_and(|groups| groups.remove(group).is_some());
    if removed && path.exists() {
        let temporary = path.with_extension(format!("json.{}.tmp", std::process::id()));
        tokio::fs::write(&temporary, serde_json::to_vec_pretty(&cache)?).await?;
        tokio::fs::rename(&temporary, &path).await?;
    }
    Ok(())
}

fn clear_crm_manager_cache_groups(
    cache: &mut serde_json::Value,
    requested: &std::collections::HashSet<String>,
    clear_all: bool,
) -> Vec<String> {
    let Some(groups) = cache
        .get_mut("groups")
        .and_then(serde_json::Value::as_object_mut)
    else {
        return Vec::new();
    };
    if clear_all {
        let cleared = groups.keys().cloned().collect();
        groups.clear();
        return cleared;
    }
    requested
        .iter()
        .filter_map(|group| groups.remove(group).map(|_| group.clone()))
        .collect()
}

fn crm_manager_cache_invalidation_group(operation: &str) -> Option<&'static str> {
    match operation {
        "crm-assignment-rule-create" | "crm-assignment-rule-update" => Some("assignment-rules"),
        _ => None,
    }
}

pub(crate) async fn handle_api_crm_aux_operation(
    handle: &RunnerHandle,
    operation: &str,
    payload: serde_json::Value,
) -> Result<(u16, &'static str, String)> {
    let Some(group) = crm_manager_cache_group(operation) else {
        let result = handle_api_crm_operation(
            handle,
            operation,
            payload,
            String::new(),
            std::time::Duration::from_secs(180),
        )
        .await?;
        if result.0 == 200 {
            if let Some(group) = crm_manager_cache_invalidation_group(operation) {
                if let Err(error) = invalidate_crm_manager_cache_group(handle, group).await {
                    warn!(
                        "Could not invalidate CRM Manager cache group={}: {:#}",
                        group, error
                    );
                }
            }
        }
        return Ok(result);
    };
    let path = crm_manager_cache_path(handle);
    let group_guard = crm_manager_cache_group_lock(group).await;
    let _group_guard = group_guard.lock().await;
    if let Some(response) = cached_crm_manager_response(&path, group).await {
        info!("CRM Manager cache hit group={}", group);
        return Ok((200, "application/json", response));
    }

    let result = handle_api_crm_operation(
        handle,
        operation,
        payload,
        String::new(),
        std::time::Duration::from_secs(180),
    )
    .await?;
    if result.0 == 200 {
        let parsed = serde_json::from_str::<serde_json::Value>(&result.2).ok();
        if parsed
            .as_ref()
            .and_then(|value| value.get("success"))
            .and_then(serde_json::Value::as_bool)
            == Some(true)
        {
            if let Err(error) = store_crm_manager_response(&path, group, &result.2).await {
                warn!(
                    "Could not persist CRM Manager cache group={}: {:#}",
                    group, error
                );
            }
        }
    }
    Ok(result)
}

pub(crate) async fn handle_api_crm_calls_report(
    handle: &RunnerHandle,
) -> Result<(u16, &'static str, String)> {
    handle_api_crm_operation(
        handle,
        "crm-calls-report",
        serde_json::json!({}),
        String::new(),
        std::time::Duration::from_secs(900),
    )
    .await
}

async fn handle_api_crm_operation(
    handle: &RunnerHandle,
    operation: &str,
    payload: serde_json::Value,
    requested_id: String,
    timeout: std::time::Duration,
) -> Result<(u16, &'static str, String)> {
    let cfg = load_runner_config(handle).await?;
    let Some(app) = cfg
        .registered_apps
        .iter()
        .find(|app| is_crm_backend_app(app))
    else {
        return Ok((404, "application/json", serde_json::json!({
            "success": false,
            "error": {"code": "crm_backend_not_registered", "message": "Register crm.exe in Runner Applications first."}
        }).to_string()));
    };
    if app.executable_path.trim().is_empty() {
        return Ok((400, "application/json", serde_json::json!({
            "success": false,
            "error": {"code": "crm_executable_missing", "message": "The registered CRM executable path is empty."}
        }).to_string()));
    }

    let executable = crate::runner::engine::validation::resolve_executable(&app.executable_path);
    let config_path = if app.config_path.trim().is_empty() {
        None
    } else {
        Some(crate::runner::engine::validation::resolve_relative_to_exe_dir(&app.config_path))
    };
    static REQUEST_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let request_id = if requested_id.trim().is_empty() {
        format!(
            "runner-crm-{}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
            REQUEST_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        )
    } else {
        requested_id
    };
    let is_record_query = matches!(
        operation,
        "crm-tickets-list" | "crm-leads-list" | "crm-calls-list"
    );
    let (cancel_sender, cancel_receiver) = tokio::sync::watch::channel(false);
    if is_record_query {
        crm_record_cancellations()
            .lock()
            .await
            .insert(request_id.clone(), cancel_sender);
    }
    let request = crm_tool::process_contract::ProcessRequest {
        protocol_version: crm_tool::process_contract::PROCESS_PROTOCOL_VERSION,
        request_id: request_id.clone(),
        operation: operation.to_string(),
        payload,
    };

    let operation_started = std::time::Instant::now();
    super::routes::write_crm_manager_log(serde_json::json!({
        "event": "backend_operation_started",
        "operation": operation,
        "executable": executable.file_name().and_then(|name| name.to_str()).unwrap_or("crm.exe")
    }))
    .await;
    let response = match crate::runner::engine::backend_process::run_backend_process_cancellable(
        &executable,
        &request,
        timeout,
        config_path.as_deref(),
        cancel_receiver,
    )
    .await
    {
        Ok(response) => response,
        Err(error) => {
            if is_record_query {
                crm_record_cancellations().lock().await.remove(&request_id);
                crm_record_cancellation_notify().notify_one();
            }
            if error.code == "backend_cancelled" {
                return Ok((409, "application/json", serde_json::json!({"success": false, "error": {"code": "backend_cancelled", "message": "CRM query was cancelled"}}).to_string()));
            }
            let status = if error.code == "backend_timeout" {
                504
            } else {
                502
            };
            super::routes::write_crm_manager_log(serde_json::json!({
                "event": "backend_operation_failed",
                "operation": operation,
                "duration_ms": operation_started.elapsed().as_millis(),
                "error_code": error.code,
                "outcome_unknown": error.outcome_unknown
            }))
            .await;
            return Ok((
                status,
                "application/json",
                serde_json::json!({
                    "success": false,
                    "outcome_unknown": error.outcome_unknown,
                    "error": {"code": error.code, "message": error.message}
                })
                .to_string(),
            ));
        }
    };
    if is_record_query {
        crm_record_cancellations().lock().await.remove(&request_id);
        crm_record_cancellation_notify().notify_one();
    }
    if !response.ok {
        let code = response
            .error
            .as_ref()
            .map(|error| error.code.as_str())
            .unwrap_or("backend_operation_failed");
        super::routes::write_crm_manager_log(serde_json::json!({
            "event": "backend_operation_failed",
            "operation": operation,
            "duration_ms": operation_started.elapsed().as_millis(),
            "error_code": code
        }))
        .await;
    } else {
        let result_count = response.data.as_ref().and_then(|data| {
            data.as_array()
                .or_else(|| {
                    data.get("records")
                        .and_then(serde_json::Value::as_array)
                        .or_else(|| data.get("files").and_then(serde_json::Value::as_array))
                })
                .map(Vec::len)
        });
        super::routes::write_crm_manager_log(serde_json::json!({
            "event": "backend_operation_completed",
            "operation": operation,
            "duration_ms": operation_started.elapsed().as_millis(),
            "result_count": result_count
        }))
        .await;
    }

    if !response.ok {
        let error = response
            .error
            .unwrap_or(crm_tool::process_contract::ProcessError {
                code: "backend_operation_failed".to_string(),
                message: "CRM backend operation failed".to_string(),
                http_status: None,
                tracking_id: None,
            });
        return Ok((
            502,
            "application/json",
            serde_json::json!({
                "success": false,
                "outcome_unknown": false,
                "error": {"code": error.code, "message": error.message}
            })
            .to_string(),
        ));
    }

    let data = response.data.unwrap_or_else(|| serde_json::json!({}));
    Ok((
        200,
        "application/json",
        serde_json::json!({
            "success": true,
            "data": data
        })
        .to_string(),
    ))
}

pub(crate) async fn handle_api_crm_calls_download(
    handle: &RunnerHandle,
    file_name: &str,
) -> Result<(u16, &'static str, String)> {
    let safe_name = std::path::Path::new(file_name);
    if file_name.trim().is_empty()
        || !file_name.starts_with("call_logs_")
        || !file_name.to_ascii_lowercase().ends_with(".csv")
        || safe_name.components().count() != 1
        || safe_name.file_name().and_then(std::ffi::OsStr::to_str) != Some(file_name)
    {
        return Ok((400, "application/json", serde_json::json!({
            "success": false,
            "error": {"code": "invalid_report_name", "message": "Invalid Calls report filename."}
        }).to_string()));
    }

    let cfg = load_runner_config(handle).await?;
    let Some(app) = cfg
        .registered_apps
        .iter()
        .find(|app| is_crm_backend_app(app))
    else {
        return Ok((404, "application/json", serde_json::json!({
            "success": false,
            "error": {"code": "crm_backend_not_registered", "message": "Register crm.exe in Runner Applications first."}
        }).to_string()));
    };
    let executable = crate::runner::engine::validation::resolve_executable(&app.executable_path);
    let exe_dir = executable
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."));
    let config_path = if app.config_path.trim().is_empty() {
        None
    } else {
        Some(crate::runner::engine::validation::resolve_relative_to_exe_dir(&app.config_path))
    };
    let custom_folder = config_path
        .as_deref()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|value| {
            value
                .get("custom_download_folder")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
        .filter(|path| !path.trim().is_empty());
    let download_dir = match custom_folder {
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
    let canonical_dir = match tokio::fs::canonicalize(&download_dir).await {
        Ok(path) => path,
        Err(_) => return Ok((404, "application/json", serde_json::json!({
            "success": false,
            "error": {"code": "report_directory_missing", "message": "CRM report download directory was not found."}
        }).to_string())),
    };
    let candidate = canonical_dir.join(file_name);
    let canonical_file = match tokio::fs::canonicalize(&candidate).await {
        Ok(path) if path.parent() == Some(canonical_dir.as_path()) => path,
        _ => return Ok((404, "application/json", serde_json::json!({
            "success": false,
            "error": {"code": "report_not_found", "message": "The requested Calls report was not found."}
        }).to_string())),
    };
    let bytes = tokio::fs::read(&canonical_file).await?;
    match String::from_utf8(bytes) {
        Ok(csv) => Ok((200, "text/csv; charset=utf-8", csv)),
        Err(_) => Ok((415, "application/json", serde_json::json!({
            "success": false,
            "error": {"code": "report_encoding_unsupported", "message": "The Calls report is not UTF-8 encoded."}
        }).to_string())),
    }
}

fn is_wxcc_backend_app(app: &RegisteredApp) -> bool {
    let executable_name = std::path::Path::new(&app.executable_path)
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or_default();
    app.id.eq_ignore_ascii_case("wxcc")
        || app.id.eq_ignore_ascii_case("wxcc_handler")
        || app
            .name
            .eq_ignore_ascii_case("Webex Contact Center Handler")
        || executable_name.eq_ignore_ascii_case("wxcc_handler")
        || executable_name.eq_ignore_ascii_case("wxcc_handler.exe")
}

pub(crate) async fn handle_api_wxcc_inventory(
    handle: &RunnerHandle,
) -> Result<(u16, &'static str, String)> {
    let cfg = load_runner_config(handle).await?;
    let Some(app) = cfg
        .registered_apps
        .iter()
        .find(|app| is_wxcc_backend_app(app))
    else {
        return Ok((404, "application/json", serde_json::json!({
            "success": false,
            "error": {"code": "wxcc_backend_not_registered", "message": "Register wxcc_handler.exe in Runner Applications first."}
        }).to_string()));
    };
    if app.executable_path.trim().is_empty() {
        return Ok((400, "application/json", serde_json::json!({
            "success": false,
            "error": {"code": "wxcc_executable_missing", "message": "The registered WXCC executable path is empty."}
        }).to_string()));
    }

    let executable = crate::runner::engine::validation::resolve_executable(&app.executable_path);
    let config_path = if app.config_path.trim().is_empty() {
        None
    } else {
        Some(crate::runner::engine::validation::resolve_relative_to_exe_dir(&app.config_path))
    };
    static REQUEST_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let request = crm_tool::process_contract::ProcessRequest {
        protocol_version: crm_tool::process_contract::PROCESS_PROTOCOL_VERSION,
        request_id: format!(
            "runner-wxcc-{}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
            REQUEST_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ),
        operation: "wxcc-inventory".to_string(),
        payload: serde_json::json!({}),
    };

    let response = match crate::runner::engine::backend_process::run_backend_process(
        &executable,
        &request,
        std::time::Duration::from_secs(240),
        config_path.as_deref(),
    )
    .await
    {
        Ok(response) => response,
        Err(error) => {
            let status = if error.code == "backend_timeout" {
                504
            } else {
                502
            };
            return Ok((
                status,
                "application/json",
                serde_json::json!({
                    "success": false,
                    "outcome_unknown": error.outcome_unknown,
                    "error": {"code": error.code, "message": error.message}
                })
                .to_string(),
            ));
        }
    };

    if !response.ok {
        let error = response
            .error
            .unwrap_or(crm_tool::process_contract::ProcessError {
                code: "backend_operation_failed".to_string(),
                message: "WXCC backend operation failed".to_string(),
                http_status: None,
                tracking_id: None,
            });
        return Ok((
            502,
            "application/json",
            serde_json::json!({
                "success": false,
                "outcome_unknown": false,
                "error": {"code": error.code, "message": error.message}
            })
            .to_string(),
        ));
    }

    let data = response.data.unwrap_or_else(|| serde_json::json!({}));
    Ok((
        200,
        "application/json",
        serde_json::json!({
            "success": true,
            "data": data
        })
        .to_string(),
    ))
}

pub(crate) async fn handle_api_webex_org_users(
    handle: &RunnerHandle,
) -> Result<(u16, &'static str, String)> {
    let cfg = load_runner_config(handle).await?;
    let Some(app) = cfg
        .registered_apps
        .iter()
        .find(|app| is_wxcc_backend_app(app))
    else {
        return Ok((404, "application/json", serde_json::json!({
            "success": false,
            "error": {"code": "wxcc_backend_not_registered", "message": "Register wxcc_handler.exe in Runner Applications first."}
        }).to_string()));
    };
    if app.executable_path.trim().is_empty() {
        return Ok((400, "application/json", serde_json::json!({
            "success": false,
            "error": {"code": "wxcc_executable_missing", "message": "The registered WXCC executable path is empty."}
        }).to_string()));
    }
    let executable = crate::runner::engine::validation::resolve_executable(&app.executable_path);
    let config_path = if app.config_path.trim().is_empty() {
        None
    } else {
        Some(crate::runner::engine::validation::resolve_relative_to_exe_dir(&app.config_path))
    };
    static REQUEST_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let request = crm_tool::process_contract::ProcessRequest {
        protocol_version: crm_tool::process_contract::PROCESS_PROTOCOL_VERSION,
        request_id: format!(
            "runner-webex-{}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
            REQUEST_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ),
        operation: "webex-org-users-list".to_string(),
        payload: serde_json::json!({}),
    };
    let response = match crate::runner::engine::backend_process::run_backend_process(
        &executable,
        &request,
        std::time::Duration::from_secs(240),
        config_path.as_deref(),
    )
    .await
    {
        Ok(response) => response,
        Err(error) => {
            let status = if error.code == "backend_timeout" {
                504
            } else {
                502
            };
            return Ok((
                status,
                "application/json",
                serde_json::json!({
                    "success": false,
                    "outcome_unknown": error.outcome_unknown,
                    "error": {"code": error.code, "message": error.message}
                })
                .to_string(),
            ));
        }
    };
    if !response.ok {
        let error = response
            .error
            .unwrap_or(crm_tool::process_contract::ProcessError {
                code: "backend_operation_failed".to_string(),
                message: "Webex organization user inventory failed".to_string(),
                http_status: None,
                tracking_id: None,
            });
        return Ok((
            502,
            "application/json",
            serde_json::json!({
                "success": false,
                "outcome_unknown": false,
                "error": {"code": error.code, "message": error.message}
            })
            .to_string(),
        ));
    }
    let data = response.data.unwrap_or_else(|| serde_json::json!({}));
    let status = if data
        .get("partial_success")
        .and_then(serde_json::Value::as_bool)
        == Some(true)
    {
        206
    } else {
        200
    };
    Ok((
        status,
        "application/json",
        serde_json::json!({
            "success": true,
            "data": data
        })
        .to_string(),
    ))
}

pub(crate) async fn handle_api_webex_licenses(
    handle: &RunnerHandle,
) -> Result<(u16, &'static str, String)> {
    let cfg = load_runner_config(handle).await?;
    let Some(app) = cfg
        .registered_apps
        .iter()
        .find(|app| is_wxcc_backend_app(app))
    else {
        return Ok((404, "application/json", serde_json::json!({
            "success": false,
            "error": {"code": "wxcc_backend_not_registered", "message": "Register wxcc_handler.exe in Runner Applications first."}
        }).to_string()));
    };
    if app.executable_path.trim().is_empty() {
        return Ok((400, "application/json", serde_json::json!({
            "success": false,
            "error": {"code": "wxcc_executable_missing", "message": "The registered WXCC executable path is empty."}
        }).to_string()));
    }
    let executable = crate::runner::engine::validation::resolve_executable(&app.executable_path);
    let config_path = if app.config_path.trim().is_empty() {
        None
    } else {
        Some(crate::runner::engine::validation::resolve_relative_to_exe_dir(&app.config_path))
    };
    static REQUEST_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let request = crm_tool::process_contract::ProcessRequest {
        protocol_version: crm_tool::process_contract::PROCESS_PROTOCOL_VERSION,
        request_id: format!(
            "runner-webex-licenses-{}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
            REQUEST_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ),
        operation: "webex-licenses-list".to_string(),
        payload: serde_json::json!({}),
    };
    let response = match crate::runner::engine::backend_process::run_backend_process(
        &executable,
        &request,
        std::time::Duration::from_secs(120),
        config_path.as_deref(),
    )
    .await
    {
        Ok(response) => response,
        Err(error) => {
            let status = if error.code == "backend_timeout" {
                504
            } else {
                502
            };
            return Ok((
                status,
                "application/json",
                serde_json::json!({
                    "success": false,
                    "outcome_unknown": error.outcome_unknown,
                    "error": {"code": error.code, "message": error.message}
                })
                .to_string(),
            ));
        }
    };
    if !response.ok {
        let error = response
            .error
            .unwrap_or(crm_tool::process_contract::ProcessError {
                code: "backend_operation_failed".to_string(),
                message: "Webex license inventory failed".to_string(),
                http_status: None,
                tracking_id: None,
            });
        return Ok((
            502,
            "application/json",
            serde_json::json!({
                "success": false,
                "outcome_unknown": false,
                "error": {"code": error.code, "message": error.message}
            })
            .to_string(),
        ));
    }
    Ok((
        200,
        "application/json",
        serde_json::json!({
            "success": true,
            "data": response.data.unwrap_or_else(|| serde_json::json!({}))
        })
        .to_string(),
    ))
}

pub(crate) async fn handle_api_webex_locations(
    handle: &RunnerHandle,
) -> Result<(u16, &'static str, String)> {
    run_wxcc_user_mutation(handle, "webex-locations-list", serde_json::json!({})).await
}

pub(crate) async fn handle_api_webex_workspaces(
    handle: &RunnerHandle,
) -> Result<(u16, &'static str, String)> {
    run_wxcc_user_mutation(handle, "webex-workspaces-list", serde_json::json!({})).await
}

pub(crate) async fn handle_api_webex_places(
    handle: &RunnerHandle,
) -> Result<(u16, &'static str, String)> {
    run_wxcc_user_mutation(handle, "webex-places-list", serde_json::json!({})).await
}

fn wxcc_upstream_http_status(status: Option<u16>) -> u16 {
    status
        .filter(|status| (400..=599).contains(status))
        .unwrap_or(502)
}

async fn run_wxcc_user_mutation(
    handle: &RunnerHandle,
    operation: &str,
    payload: serde_json::Value,
) -> Result<(u16, &'static str, String)> {
    let cfg = load_runner_config(handle).await?;
    let Some(app) = cfg
        .registered_apps
        .iter()
        .find(|app| is_wxcc_backend_app(app))
    else {
        return Ok((404, "application/json", serde_json::json!({
            "success": false,
            "error": {"code": "wxcc_backend_not_registered", "message": "Register wxcc_handler.exe in Runner Applications first."}
        }).to_string()));
    };
    if app.executable_path.trim().is_empty() {
        return Ok((400, "application/json", serde_json::json!({
            "success": false,
            "error": {"code": "wxcc_executable_missing", "message": "The registered WXCC executable path is empty."}
        }).to_string()));
    }
    let executable = crate::runner::engine::validation::resolve_executable(&app.executable_path);
    let config_path = if app.config_path.trim().is_empty() {
        None
    } else {
        Some(crate::runner::engine::validation::resolve_relative_to_exe_dir(&app.config_path))
    };
    static REQUEST_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let request = crm_tool::process_contract::ProcessRequest {
        protocol_version: crm_tool::process_contract::PROCESS_PROTOCOL_VERSION,
        request_id: format!(
            "runner-webex-mutation-{}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
            REQUEST_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ),
        operation: operation.to_string(),
        payload,
    };
    let response = match crate::runner::engine::backend_process::run_backend_process(
        &executable,
        &request,
        std::time::Duration::from_secs(180),
        config_path.as_deref(),
    )
    .await
    {
        Ok(response) => response,
        Err(error) => {
            let status = if error.code == "backend_timeout" {
                504
            } else {
                502
            };
            return Ok((
                status,
                "application/json",
                serde_json::json!({
                    "success": false,
                    "outcome_unknown": error.outcome_unknown,
                    "error": {"code": error.code, "message": error.message}
                })
                .to_string(),
            ));
        }
    };
    if !response.ok {
        let error = response
            .error
            .unwrap_or(crm_tool::process_contract::ProcessError {
                code: "backend_operation_failed".to_string(),
                message: "Backend user operation failed".to_string(),
                http_status: None,
                tracking_id: None,
            });
        let outcome_unknown = error.code == "outcome_unknown";
        let status = wxcc_upstream_http_status(error.http_status);
        return Ok((
            status,
            "application/json",
            serde_json::json!({
                "success": false,
                "outcome_unknown": outcome_unknown,
                "error": {
                    "code": error.code,
                    "message": error.message,
                    "tracking_id": error.tracking_id
                }
            })
            .to_string(),
        ));
    }
    Ok((
        200,
        "application/json",
        serde_json::json!({
            "success": true,
            "data": response.data.unwrap_or_else(|| serde_json::json!({}))
        })
        .to_string(),
    ))
}

pub(crate) async fn handle_api_webex_user_create(
    handle: &RunnerHandle,
    body: &str,
) -> Result<(u16, &'static str, String)> {
    let payload: serde_json::Value = match serde_json::from_str::<serde_json::Value>(body) {
        Ok(value) if value.is_object() => value,
        _ => return Ok((400, "application/json", serde_json::json!({
            "success": false, "error": {"code": "invalid_payload", "message": "Request body must be a JSON object."}
        }).to_string())),
    };
    run_wxcc_user_mutation(handle, "webex-user-create", payload).await
}

pub(crate) async fn handle_api_webex_user_update(
    handle: &RunnerHandle,
    body: &str,
) -> Result<(u16, &'static str, String)> {
    let payload: serde_json::Value = match serde_json::from_str::<serde_json::Value>(body) {
        Ok(value) if value.is_object() => value,
        _ => return Ok((400, "application/json", serde_json::json!({
            "success": false, "error": {"code": "invalid_payload", "message": "Request body must be a JSON object."}
        }).to_string())),
    };
    run_wxcc_user_mutation(handle, "webex-user-update", payload).await
}

pub(crate) async fn handle_api_webex_user_status(
    handle: &RunnerHandle,
    body: &str,
) -> Result<(u16, &'static str, String)> {
    let payload: serde_json::Value = match serde_json::from_str::<serde_json::Value>(body) {
        Ok(value) if value.is_object() => value,
        _ => return Ok((400, "application/json", serde_json::json!({
            "success": false, "error": {"code": "invalid_payload", "message": "Request body must be a JSON object."}
        }).to_string())),
    };
    run_wxcc_user_mutation(handle, "webex-user-status", payload).await
}

pub(crate) async fn handle_api_webex_user_licenses(
    handle: &RunnerHandle,
    body: &str,
) -> Result<(u16, &'static str, String)> {
    let payload: serde_json::Value = match serde_json::from_str::<serde_json::Value>(body) {
        Ok(value) if value.is_object() => value,
        _ => return Ok((400, "application/json", serde_json::json!({
            "success": false,
            "error": {"code": "invalid_payload", "message": "Request body must be a JSON object."}
        }).to_string())),
    };
    run_wxcc_user_mutation(handle, "webex-user-licenses-assign", payload).await
}

pub(crate) async fn handle_api_wxcc_user_get(
    handle: &RunnerHandle,
    user_id: &str,
) -> Result<(u16, &'static str, String)> {
    if user_id.trim().is_empty() || user_id.contains('/') {
        return Ok((
            400,
            "application/json",
            serde_json::json!({
                "success": false,
                "error": {"code": "invalid_user_id", "message": "A valid WxCC user ID is required."}
            })
            .to_string(),
        ));
    }
    run_wxcc_user_mutation(
        handle,
        "wxcc-user-get",
        serde_json::json!({
            "user_id": user_id
        }),
    )
    .await
}

pub(crate) async fn handle_api_wxcc_user_update(
    handle: &RunnerHandle,
    body: &str,
) -> Result<(u16, &'static str, String)> {
    let payload: serde_json::Value = match serde_json::from_str::<serde_json::Value>(body) {
        Ok(value) if value.is_object() => value,
        _ => return Ok((400, "application/json", serde_json::json!({
            "success": false,
            "error": {"code": "invalid_payload", "message": "Request body must be a JSON object."}
        }).to_string())),
    };
    run_wxcc_user_mutation(handle, "wxcc-user-update", payload).await
}

pub(crate) async fn handle_api_apps_list(
    handle: &RunnerHandle,
) -> Result<(u16, &'static str, String)> {
    let cfg = load_runner_config(handle).await?;
    let body = serde_json::to_string(&cfg.registered_apps)?;
    Ok((200, "application/json", body))
}

pub(crate) async fn handle_api_task_preview(
    handle: &RunnerHandle,
    values: &HashMap<String, String>,
) -> Result<(u16, &'static str, String)> {
    let cfg = match load_runner_config(handle).await {
        Ok(cfg) => cfg,
        Err(error) => {
            let body = serde_json::json!({
                "success": false,
                "error": format!("Failed to load runner configuration: {}", error)
            });
            return Ok((500, "application/json", body.to_string()));
        }
    };
    let task = match build_task_from_values(values, None, &cfg.working_hours_profiles) {
        Ok(t) => t,
        Err(e) => {
            let json_err = serde_json::json!({
                "success": false,
                "error": format!("Task validation error: {}", e)
            });
            return Ok((200, "application/json", json_err.to_string()));
        }
    };

    let period_mode_str = values
        .get("period_mode")
        .map(|s| s.trim().to_lowercase())
        .unwrap_or_default();
    let period_mode = match period_mode_str.as_str() {
        "daily" => PeriodMode::Daily,
        "monthly" => PeriodMode::Monthly,
        "quarterly" => PeriodMode::Quarterly,
        "a_month" => PeriodMode::AMonth,
        "a_quarter" => PeriodMode::AQuarter,
        _ => PeriodMode::Custom,
    };

    let start_date = values
        .get("start_date")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let end_date = values
        .get("end_date")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let app_id = values.get("app_id").cloned().unwrap_or_default();

    let mut app_spec = ExternalAppSpec {
        app_id,
        args: HashMap::new(),
        period_mode,
        start_date,
        end_date,
        start_date_arg: values
            .get("start_date_arg")
            .cloned()
            .filter(|s| !s.is_empty()),
        end_date_arg: values
            .get("end_date_arg")
            .cloned()
            .filter(|s| !s.is_empty()),
    };
    if let Some(args_str) = values.get("args") {
        if let Ok(args_map) = serde_json::from_str::<HashMap<String, String>>(args_str) {
            app_spec.args = args_map;
        }
    }

    let now = Timestamp::now();
    match generate_upcoming_executions_for_app(&task, &app_spec, now, 10) {
        Ok(occurrences) => {
            let items: Vec<_> = occurrences
                .into_iter()
                .map(|occ| {
                    let local_dt = occ.scheduled_at.to_zoned_datetime(TimeZone::system());
                    serde_json::json!({
                        "period_start": occ.period.start_date.strftime("%Y-%m-%d").to_string(),
                        "period_end": occ.period.end_date.strftime("%Y-%m-%d").to_string(),
                        "scheduled_at_iso": occ.scheduled_at.to_string(),
                        "scheduled_at_formatted": local_dt.strftime("%b %d, %Y %I:%M %p local").to_string(),
                    })
                })
                .collect();

            let res = serde_json::json!({
                "success": true,
                "executions": items
            });
            Ok((200, "application/json", res.to_string()))
        }
        Err(e) => {
            let json_err = serde_json::json!({
                "success": false,
                "error": format!("Preview calculation error: {}", e)
            });
            Ok((200, "application/json", json_err.to_string()))
        }
    }
}

fn build_app_manifest_command(
    app: &RegisteredApp,
) -> (
    tokio::process::Command,
    std::path::PathBuf,
    Vec<std::ffi::OsString>,
) {
    let executable = crate::runner::engine::validation::resolve_executable(&app.executable_path);
    let mut command = tokio::process::Command::new(&executable);
    crate::runner::engine::process::configure_hidden_console(command.as_std_mut());
    let mut args = vec![std::ffi::OsString::from("--manifest")];

    let executable_name = std::path::Path::new(&app.executable_path)
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let is_crm_app = app.id.eq_ignore_ascii_case("crm")
        || app.name.eq_ignore_ascii_case("CRM One-Shot Fetcher")
        || executable_name.eq_ignore_ascii_case("crm");
    if is_crm_app && !app.config_path.trim().is_empty() {
        let config_path =
            crate::runner::engine::validation::resolve_relative_to_exe_dir(&app.config_path);
        args.push(std::ffi::OsString::from("--config"));
        args.push(config_path.into_os_string());
    }
    command.args(&args);
    (command, executable, args)
}

pub(crate) async fn handle_api_apps_manifest(
    handle: &RunnerHandle,
    app_id: &str,
) -> Result<(u16, &'static str, String)> {
    let cfg = load_runner_config(handle).await?;
    if let Some(app) = cfg.registered_apps.iter().find(|a| a.id == app_id) {
        if app.executable_path.trim().is_empty() {
            return Ok((
                400,
                "application/json",
                "{\"error\": \"App executable path is missing\"}".to_string(),
            ));
        }

        let (mut child_cmd, _, _) = build_app_manifest_command(app);
        child_cmd
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let spawn_res = child_cmd.spawn();
        let output_res = match spawn_res {
            Ok(child) => {
                let child_pid = child.id();
                match tokio::time::timeout(
                    std::time::Duration::from_secs(30),
                    child.wait_with_output(),
                )
                .await
                {
                    Ok(res) => res,
                    Err(_) => {
                        if let Some(pid) = child_pid {
                            #[cfg(target_os = "windows")]
                            {
                                let _ = tokio::process::Command::new("taskkill")
                                    .args(["/F", "/T", "/PID", &pid.to_string()])
                                    .stdout(std::process::Stdio::null())
                                    .stderr(std::process::Stdio::null())
                                    .status()
                                    .await;
                            }
                            #[cfg(not(target_os = "windows"))]
                            {
                                let _ = tokio::process::Command::new("pkill")
                                    .args(["-P", &pid.to_string()])
                                    .stdout(std::process::Stdio::null())
                                    .stderr(std::process::Stdio::null())
                                    .status()
                                    .await;
                            }
                        }
                        return Ok((
                            500,
                            "application/json",
                            "{\"error\": \"App manifest execution timed out\"}".to_string(),
                        ));
                    }
                }
            }
            Err(e) => Err(e),
        };

        match output_res {
            Ok(output) => {
                if output.status.success() {
                    let mut body = String::from_utf8_lossy(&output.stdout).to_string();
                    if body.trim().is_empty() {
                        body = "{}".to_string();
                    }
                    Ok((200, "application/json", body))
                } else {
                    let err_msg = String::from_utf8_lossy(&output.stderr);
                    Ok((
                        500,
                        "application/json",
                        format!(
                            "{{\"error\": \"App returned error: {}\"}}",
                            js_escape(&err_msg)
                        ),
                    ))
                }
            }
            Err(e) => Ok((
                500,
                "application/json",
                format!(
                    "{{\"error\": \"Failed to execute app: {}\"}}",
                    js_escape(&e.to_string())
                ),
            )),
        }
    } else {
        Ok((
            404,
            "application/json",
            "{\"error\": \"App not found\"}".to_string(),
        ))
    }
}

#[cfg(test)]
mod manifest_registration_tests {
    use super::{build_app_manifest_command, manifest_plugin_api_version};
    use crate::runner::config::RegisteredApp;

    #[test]
    fn crm_manifest_command_uses_absolute_executable_and_registered_config() {
        let executable = std::env::current_exe().unwrap();
        let executable_name = executable.file_name().unwrap().to_string_lossy();
        let config = "crm_windows/config.json";
        let expected_config =
            crate::runner::engine::validation::resolve_relative_to_exe_dir(config);
        let app = RegisteredApp {
            id: "CRM".to_string(),
            name: "CRM".to_string(),
            executable_path: executable_name.into_owned(),
            config_path: config.to_string(),
            plugin_api_version: Some(1),
            allow_concurrent_tasks: false,
        };

        let (_, resolved_executable, args) = build_app_manifest_command(&app);
        assert_eq!(resolved_executable, executable);
        let args = args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert_eq!(args[0], "--manifest");
        assert_eq!(args[1], "--config");
        assert_eq!(args[2], expected_config.to_string_lossy().into_owned());
    }

    #[test]
    fn non_crm_manifest_command_does_not_receive_registered_config() {
        let executable = std::env::current_exe().unwrap();
        let app = RegisteredApp {
            id: "Tasker".to_string(),
            name: "Tasker".to_string(),
            executable_path: executable.to_string_lossy().into_owned(),
            config_path: "tasker_config.json".to_string(),
            plugin_api_version: Some(1),
            allow_concurrent_tasks: false,
        };

        let (_, _, args) = build_app_manifest_command(&app);
        let args = args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert_eq!(args, vec!["--manifest"]);
    }

    #[test]
    fn detects_versioned_process_plugin_manifests() {
        assert_eq!(
            manifest_plugin_api_version(&serde_json::json!({
                "name": "Example",
                "plugin_api_version": 1,
                "arguments": []
            })),
            Some(1)
        );
    }

    #[test]
    fn leaves_legacy_or_invalid_manifests_unversioned() {
        assert_eq!(
            manifest_plugin_api_version(&serde_json::json!({
                "name": "Legacy",
                "arguments": []
            })),
            None
        );
        assert_eq!(
            manifest_plugin_api_version(&serde_json::json!({
                "name": "Invalid",
                "plugin_api_version": "1",
                "arguments": []
            })),
            None
        );
    }
}

#[cfg(test)]
mod wxcc_upstream_http_status_tests {
    use super::wxcc_upstream_http_status;

    #[test]
    fn preserves_valid_upstream_http_statuses() {
        for status in [400, 401, 403, 404, 429, 500, 502, 503] {
            assert_eq!(wxcc_upstream_http_status(Some(status)), status);
        }
    }

    #[test]
    fn maps_missing_or_invalid_upstream_status_to_bad_gateway() {
        assert_eq!(wxcc_upstream_http_status(None), 502);
        assert_eq!(wxcc_upstream_http_status(Some(200)), 502);
        assert_eq!(wxcc_upstream_http_status(Some(399)), 502);
        assert_eq!(wxcc_upstream_http_status(Some(600)), 502);
    }
}

#[cfg(test)]
mod crm_manager_cache_tests {
    use super::{
        crm_manager_cache_entry_is_fresh, crm_manager_cache_group,
        crm_manager_cache_invalidation_group, CRM_MANAGER_CACHE_TTL_SECONDS,
    };

    #[test]
    fn all_expected_crm_manager_cache_groups_are_registered() {
        assert_eq!(
            crm_manager_cache_group("crm-master-menus-list"),
            Some("master-menus")
        );
        assert_eq!(
            crm_manager_cache_group("crm-assignment-rules-list"),
            Some("assignment-rules")
        );
        assert_eq!(
            crm_manager_cache_group("crm-call-event-options"),
            Some("call-event-options")
        );
        assert_eq!(crm_manager_cache_group("crm-tickets-list"), None);
    }

    #[test]
    fn assignment_rule_mutations_invalidate_only_assignment_rule_cache() {
        assert_eq!(
            crm_manager_cache_invalidation_group("crm-assignment-rule-create"),
            Some("assignment-rules")
        );
        assert_eq!(
            crm_manager_cache_invalidation_group("crm-assignment-rule-update"),
            Some("assignment-rules")
        );
        assert_eq!(
            crm_manager_cache_invalidation_group("crm-ticket-bulk-update"),
            None
        );
    }

    #[tokio::test]
    async fn cache_round_trip_returns_stored_json_without_rewriting_payload() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("crm-manager-cache.json");
        let response = r#"{"success":true,"data":[{"id":"team-1"}]}"#;

        super::store_crm_manager_response(&path, "master-menus", response)
            .await
            .unwrap();

        let cached = super::cached_crm_manager_response(&path, "master-menus")
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&cached).unwrap(),
            serde_json::from_str::<serde_json::Value>(response).unwrap()
        );
        assert!(
            super::cached_crm_manager_response(&path, "assignment-rules")
                .await
                .is_none()
        );
    }

    #[test]
    fn partial_and_full_cache_clear_remove_only_the_requested_groups() {
        let mut cache = serde_json::json!({
            "version": 1,
            "groups": {
                "master-menus": {"response": {"data": []}},
                "assignment-rules": {"response": {"data": []}},
                "call-event-options": {"response": {"data": []}}
            }
        });
        let partial = std::collections::HashSet::from(["assignment-rules".to_string()]);
        let cleared = super::clear_crm_manager_cache_groups(&mut cache, &partial, false);
        assert_eq!(cleared, vec!["assignment-rules"]);
        assert!(cache["groups"].get("master-menus").is_some());
        assert!(cache["groups"].get("call-event-options").is_some());
        assert!(cache["groups"].get("assignment-rules").is_none());

        let cleared = super::clear_crm_manager_cache_groups(
            &mut cache,
            &std::collections::HashSet::new(),
            true,
        );
        assert_eq!(cleared.len(), 2);
        assert_eq!(cache["groups"].as_object().unwrap().len(), 0);
    }

    #[test]
    fn cache_entries_expire_after_exactly_48_hours() {
        let now = 1_800_000_000;
        assert!(crm_manager_cache_entry_is_fresh(
            now - CRM_MANAGER_CACHE_TTL_SECONDS,
            now
        ));
        assert!(!crm_manager_cache_entry_is_fresh(
            now - CRM_MANAGER_CACHE_TTL_SECONDS - 1,
            now
        ));
        assert!(crm_manager_cache_entry_is_fresh(now + 60, now));
    }
}
