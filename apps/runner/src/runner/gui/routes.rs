#![allow(unused_imports)]
use super::handlers::*;
use super::helpers::*;
use super::templates::*;
use super::HttpRequest;
use crate::runner::config::*;
use crate::runner::engine::*;
use anyhow::{Context, Result};
use std::collections::HashMap;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tracing::{error, info};

pub async fn route_request(
    request: &HttpRequest,
    handle: &RunnerHandle,
) -> Result<(u16, &'static str, String)> {
    let (route_path, _) = split_path_and_query(&request.path);
    if !is_crm_manager_route(route_path) {
        return route_request_inner(request, handle).await;
    }

    let logged_path = if route_path.starts_with("/api/wxcc/users/") {
        "/api/wxcc/users/{user_id}"
    } else {
        route_path
    };
    let started = std::time::Instant::now();
    let result = route_request_inner(request, handle).await;
    let elapsed_ms = started.elapsed().as_millis();
    match &result {
        Ok((status, _, body)) => {
            let response_value = serde_json::from_str::<serde_json::Value>(body).ok();
            let error_code = response_value
                .as_ref()
                .and_then(|value| value.get("error")?.get("code")?.as_str().map(str::to_owned));
            let outcome = if *status >= 500 {
                "error"
            } else if *status >= 400 {
                "rejected"
            } else {
                "success"
            };
            let event = serde_json::json!({
                "event": "http_exchange",
                "method": request.method,
                "endpoint": logged_path,
                "status": status,
                "outcome": outcome,
                "duration_ms": elapsed_ms,
                "error_code": error_code,
                "request_body": serde_json::from_str::<serde_json::Value>(&request.body).ok(),
                "response_body": response_value
            });
            let _ = tokio::task::spawn_blocking(move || {
                crm_tool::http_diagnostics::write_http_exchange_log("runner", event)
            })
            .await
            .map_err(|error| tracing::error!(%error, "Runner HTTP diagnostics task failed"))
            .and_then(|result| {
                result.map_err(
                    |error| tracing::error!(%error, "Runner HTTP diagnostics write failed"),
                )
            });
            write_crm_manager_log(serde_json::json!({
                "event": "http_request",
                "method": request.method,
                "path": logged_path,
                "status": status,
                "outcome": outcome,
                "duration_ms": elapsed_ms,
                "error_code": error_code,
                "request_body": {"omitted": true, "bytes": request.body.len()},
                "response_body": {"omitted": true, "bytes": body.len()}
            }))
            .await;
        }
        Err(_error) => {
            let event = serde_json::json!({
                "event": "http_exchange",
                "method": request.method,
                "endpoint": logged_path,
                "status": 500,
                "outcome": "internal_error",
                "duration_ms": elapsed_ms,
                "error": "request handler failed",
                "request_body": serde_json::from_str::<serde_json::Value>(&request.body).ok(),
                "response_body": null
            });
            let _ = tokio::task::spawn_blocking(move || {
                crm_tool::http_diagnostics::write_http_exchange_log("runner", event)
            })
            .await
            .map_err(|error| tracing::error!(%error, "Runner HTTP diagnostics task failed"))
            .and_then(|result| {
                result.map_err(
                    |error| tracing::error!(%error, "Runner HTTP diagnostics write failed"),
                )
            });
            write_crm_manager_log(serde_json::json!({
                "event": "http_request",
                "method": request.method,
                "path": logged_path,
                "status": 500,
                "outcome": "internal_error",
                "duration_ms": elapsed_ms,
                "error": "request handler failed",
                "request_body": {"omitted": true, "bytes": request.body.len()}
            }))
            .await;
        }
    }
    result
}

fn is_crm_manager_route(path: &str) -> bool {
    path == "/crm-manager"
        || path.starts_with("/api/crm/")
        || path.starts_with("/api/webex/")
        || path.starts_with("/api/wxcc/")
}

pub(super) fn redact_crm_manager_log_value(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(object) => {
            for (key, child) in object.iter_mut() {
                let normalized = key.to_ascii_lowercase().replace(['-', '_'], "");
                if [
                    "authorization",
                    "accesstoken",
                    "refreshtoken",
                    "idtoken",
                    "token",
                    "password",
                    "clientsecret",
                    "apikey",
                    "cookie",
                    "setcookie",
                    "secret",
                    "credential",
                    "email",
                    "phone",
                    "firstname",
                    "lastname",
                    "displayname",
                    "fullname",
                    "username",
                    "contactid",
                    "patientid",
                    "uhid",
                    "patientname",
                    "agentname",
                    "userid",
                    "useremail",
                ]
                .iter()
                .any(|needle| normalized.contains(needle))
                {
                    *child = serde_json::Value::String("[REDACTED]".to_string());
                } else {
                    redact_crm_manager_log_value(child);
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                redact_crm_manager_log_value(item);
            }
        }
        _ => {}
    }
}

pub(super) async fn write_crm_manager_log(mut event: serde_json::Value) {
    static LOG_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    static SESSION_HEADER_WRITTEN: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);

    let _guard = LOG_LOCK.lock().await;
    let Ok(directory) = crm_tool::utils::executable_dir() else {
        tracing::error!("CRM Manager log: could not resolve executable directory");
        return;
    };
    let log_dir = directory.join("logs");
    if let Err(error) = tokio::fs::create_dir_all(&log_dir).await {
        tracing::error!(%error, "CRM Manager log: could not create log directory");
        return;
    }
    let path = log_dir.join("crm_manager.log");
    let file_is_new = !tokio::fs::try_exists(&path).await.unwrap_or(false);

    if let Some(object) = event.as_object_mut() {
        object.insert(
            "timestamp_utc".to_string(),
            serde_json::Value::String(jiff::Timestamp::now().to_string()),
        );
        object.insert(
            "app_name".to_string(),
            serde_json::Value::String("crm_manager".to_string()),
        );
        object.insert(
            "build_commit".to_string(),
            serde_json::Value::String(crm_tool::utils::build_metadata().commit_sha.to_string()),
        );
        object.insert(
            "session_id".to_string(),
            serde_json::Value::String(crm_tool::utils::process_session_id().to_string()),
        );
        object.insert(
            "process_id".to_string(),
            serde_json::json!(std::process::id()),
        );
    }
    let mut line = match serde_json::to_vec(&event) {
        Ok(bytes) => bytes,
        Err(error) => {
            tracing::error!(%error, "CRM Manager log: could not serialize event");
            return;
        }
    };
    line.push(b'\n');

    let mut file = match tokio::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .await
    {
        Ok(file) => file,
        Err(error) => {
            tracing::error!(%error, "CRM Manager log: could not open file");
            return;
        }
    };
    if file_is_new || !SESSION_HEADER_WRITTEN.load(std::sync::atomic::Ordering::Acquire) {
        let header = crm_tool::utils::log_metadata_header("crm_manager");
        if let Err(error) = tokio::io::AsyncWriteExt::write_all(&mut file, header.as_bytes()).await
        {
            tracing::error!(%error, "CRM Manager log: could not write metadata header");
            return;
        }
        SESSION_HEADER_WRITTEN.store(true, std::sync::atomic::Ordering::Release);
    }
    if let Err(error) = tokio::io::AsyncWriteExt::write_all(&mut file, &line).await {
        tracing::error!(%error, "CRM Manager log: append failed");
    }
}

async fn route_request_inner(
    request: &HttpRequest,
    handle: &RunnerHandle,
) -> Result<(u16, &'static str, String)> {
    let (route_path, query_string) = split_path_and_query(&request.path);
    let query = parse_query_string(query_string);

    let is_mutation_route = route_path == "/create"
        || route_path.starts_with("/update/")
        || route_path.starts_with("/delete/")
        || route_path == "/groups/create"
        || route_path.starts_with("/groups/delete/")
        || route_path.starts_with("/groups/run/")
        || route_path == "/run-all"
        || route_path.starts_with("/run/")
        || route_path.starts_with("/enable/")
        || route_path.starts_with("/disable/")
        || route_path == "/working-hours/create"
        || route_path.starts_with("/working-hours/update/")
        || route_path.starts_with("/working-hours/delete/")
        || route_path == "/api/crm/calls/report"
        || route_path.starts_with("/api/crm/facebook/forms/")
        || route_path == "/api/webex/users/create"
        || route_path == "/api/webex/users/update"
        || route_path == "/api/webex/users/status"
        || route_path == "/api/webex/users/licenses"
        || route_path == "/api/wxcc/users/update"
        || route_path == "/apps/create"
        || route_path.starts_with("/apps/update/")
        || route_path.starts_with("/apps/delete/")
        || route_path.starts_with("/apps/wxcc/login/");

    if request.method == "GET" && is_mutation_route {
        return Ok((
            405,
            "text/plain; charset=utf-8",
            "Method Not Allowed".to_string(),
        ));
    }

    if request.method == "GET" && route_path == "/" {
        return handle_dashboard(handle, &query).await;
    }
    if request.method == "GET" && route_path == "/groups" {
        return handle_task_groups_page(handle).await;
    }
    if request.method == "GET" && route_path.starts_with("/groups/preview/") {
        let group_id = route_path.trim_start_matches("/groups/preview/");
        return handle_task_group_preview(handle, group_id).await;
    }
    if request.method == "POST" && route_path == "/groups/create" {
        let values = parse_query_string(&request.body);
        return handle_task_group_create(handle, &values).await;
    }
    if request.method == "POST" && route_path.starts_with("/groups/delete/") {
        let group_id = route_path.trim_start_matches("/groups/delete/");
        return handle_task_group_delete(handle, group_id).await;
    }
    if request.method == "POST" && route_path.starts_with("/groups/run/") {
        let group_id = route_path.trim_start_matches("/groups/run/");
        return handle_task_group_run(handle, group_id).await;
    }
    if request.method == "GET" && route_path == "/crm-manager" {
        return Ok((200, "text/html; charset=utf-8", render_crm_manager_page()));
    }
    if request.method == "GET" && route_path == "/status" {
        return handle_status_api(handle).await;
    }
    if request.method == "GET" && route_path == "/tasks" {
        return handle_tasks_api(handle).await;
    }
    if request.method == "GET" && route_path == "/new-task" {
        return handle_new_task_page(handle).await;
    }
    if request.method == "GET" && route_path.starts_with("/edit/") {
        let task_id = route_path.trim_start_matches("/edit/");
        return handle_edit_task_page(handle, task_id).await;
    }
    if request.method == "POST" && route_path == "/create" {
        let values = parse_query_string(&request.body);
        return handle_create_task(handle, &values).await;
    }
    if request.method == "POST" && route_path.starts_with("/update/") {
        let task_id = route_path.trim_start_matches("/update/");
        let values = parse_query_string(&request.body);
        return handle_update_task(handle, task_id, &values).await;
    }
    if request.method == "POST" && route_path.starts_with("/delete/") {
        let task_id = route_path.trim_start_matches("/delete/");
        return handle_delete_task(handle, task_id).await;
    }
    if request.method == "POST" && route_path == "/run-all" {
        return handle_run_all(handle).await;
    }
    if request.method == "POST" && route_path.starts_with("/run/") {
        let task_id = route_path.trim_start_matches("/run/");
        return handle_run_task(handle, task_id).await;
    }
    if request.method == "POST" && route_path.starts_with("/enable/") {
        let task_id = route_path.trim_start_matches("/enable/");
        return handle_enable_task(handle, task_id, true).await;
    }
    if request.method == "POST" && route_path.starts_with("/disable/") {
        let task_id = route_path.trim_start_matches("/disable/");
        return handle_enable_task(handle, task_id, false).await;
    }

    if request.method == "GET" && route_path == "/working-hours" {
        return handle_wh_page(handle).await;
    }
    if request.method == "GET" && route_path == "/working-hours/new" {
        return handle_wh_new_page(handle).await;
    }
    if request.method == "GET" && route_path.starts_with("/working-hours/edit/") {
        let id = route_path.trim_start_matches("/working-hours/edit/");
        return handle_wh_edit_page(handle, id).await;
    }
    if request.method == "POST" && route_path == "/working-hours/create" {
        let values = parse_query_string(&request.body);
        return handle_wh_create(handle, &values).await;
    }
    if request.method == "POST" && route_path.starts_with("/working-hours/update/") {
        let id = route_path.trim_start_matches("/working-hours/update/");
        let values = parse_query_string(&request.body);
        return handle_wh_update(handle, id, &values).await;
    }
    if request.method == "POST" && route_path.starts_with("/working-hours/delete/") {
        let id = route_path.trim_start_matches("/working-hours/delete/");
        return handle_wh_delete(handle, id).await;
    }
    if request.method == "GET" && route_path == "/apps" {
        return handle_apps_page(handle).await;
    }
    if request.method == "GET" && route_path.starts_with("/apps/edit/") {
        let app_id = route_path.trim_start_matches("/apps/edit/");
        return handle_app_edit_page(handle, app_id).await;
    }
    if request.method == "POST" && route_path == "/apps/create" {
        let values = parse_query_string(&request.body);
        return handle_apps_create(handle, &values).await;
    }
    if request.method == "POST" && route_path.starts_with("/apps/update/") {
        let app_id = route_path.trim_start_matches("/apps/update/");
        let values = parse_query_string(&request.body);
        return handle_apps_update(handle, app_id, &values).await;
    }
    if request.method == "POST" && route_path.starts_with("/apps/delete/") {
        let app_id = route_path.trim_start_matches("/apps/delete/");
        return handle_apps_delete(handle, app_id).await;
    }
    if request.method == "POST" && route_path.starts_with("/apps/wxcc/login/") {
        let app_id = route_path.trim_start_matches("/apps/wxcc/login/");
        return handle_wxcc_login(handle, app_id).await;
    }
    if request.method == "GET" && route_path == "/api/crm/users" {
        return handle_api_crm_users(handle).await;
    }
    if request.method == "POST" && route_path == "/api/crm/users" {
        let payload = serde_json::from_str::<serde_json::Value>(&request.body).unwrap_or_default();
        return handle_api_crm_aux_operation(handle, "crm-user-create", payload).await;
    }
    if request.method == "POST" && route_path == "/api/crm/users/bulk" {
        let payload = serde_json::from_str::<serde_json::Value>(&request.body).unwrap_or_default();
        return handle_api_crm_aux_operation(handle, "crm-users-bulk-update", payload).await;
    }
    if request.method == "PUT" && route_path.starts_with("/api/crm/users/") {
        let id = route_path.trim_start_matches("/api/crm/users/");
        let payload = serde_json::from_str::<serde_json::Value>(&request.body).unwrap_or_default();
        return handle_api_crm_aux_operation(
            handle,
            "crm-user-update",
            serde_json::json!({"id": id, "body": payload}),
        )
        .await;
    }
    if request.method == "POST" && route_path.starts_with("/api/crm/agent-profiles/") {
        let id = route_path.trim_start_matches("/api/crm/agent-profiles/");
        let payload = serde_json::from_str::<serde_json::Value>(&request.body).unwrap_or_default();
        return handle_api_crm_aux_operation(
            handle,
            "crm-agent-profile-update",
            serde_json::json!({"id": id, "body": payload}),
        )
        .await;
    }
    if request.method == "POST" && route_path == "/api/crm/tickets/bulk" {
        let payload = serde_json::from_str::<serde_json::Value>(&request.body).unwrap_or_default();
        return handle_api_crm_aux_operation(handle, "crm-bulk-ticket-update", payload).await;
    }
    if request.method == "GET" && route_path == "/api/crm/calls/event-options" {
        return handle_api_crm_aux_operation(
            handle,
            "crm-call-event-options",
            serde_json::json!({}),
        )
        .await;
    }
    if request.method == "POST" && route_path == "/api/crm/calls/bulk" {
        let payload = serde_json::from_str::<serde_json::Value>(&request.body).unwrap_or_default();
        return handle_api_crm_aux_operation(handle, "crm-bulk-call-update", payload).await;
    }
    if request.method == "GET" && route_path == "/api/crm/logs" {
        return handle_api_crm_logs(handle).await;
    }
    if request.method == "GET" && route_path == "/api/crm/tickets" {
        return handle_api_crm_records(handle, "tickets", &query).await;
    }
    if request.method == "GET" && route_path == "/api/crm/leads" {
        return handle_api_crm_records(handle, "leads", &query).await;
    }
    if request.method == "GET" && route_path == "/api/crm/calls" {
        return handle_api_crm_records(handle, "calls", &query).await;
    }
    if request.method == "POST" && route_path == "/api/crm/records/cancel" {
        let payload = serde_json::from_str::<serde_json::Value>(&request.body).unwrap_or_default();
        let request_id = payload
            .get("request_id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        return handle_api_crm_records_cancel(request_id).await;
    }
    if request.method == "POST" && route_path == "/api/crm/cache/clear" {
        let payload = serde_json::from_str::<serde_json::Value>(&request.body).unwrap_or_default();
        return handle_api_crm_cache_clear(handle, payload).await;
    }
    if request.method == "GET" && route_path == "/api/crm/master-menus" {
        return handle_api_crm_aux_operation(
            handle,
            "crm-master-menus-list",
            serde_json::json!({}),
        )
        .await;
    }
    if request.method == "GET" && route_path == "/api/crm/assignment-rules" {
        return handle_api_crm_aux_operation(
            handle,
            "crm-assignment-rules-list",
            serde_json::json!({}),
        )
        .await;
    }
    if request.method == "GET" && route_path.starts_with("/api/crm/assignment-rules/") {
        let id = route_path.trim_start_matches("/api/crm/assignment-rules/");
        return handle_api_crm_aux_operation(
            handle,
            "crm-assignment-rule-get",
            serde_json::json!({"id": id}),
        )
        .await;
    }
    if request.method == "POST" && route_path == "/api/crm/assignment-rules" {
        let payload = serde_json::from_str::<serde_json::Value>(&request.body).unwrap_or_default();
        return handle_api_crm_aux_operation(handle, "crm-assignment-rule-create", payload).await;
    }
    if request.method == "PUT" && route_path.starts_with("/api/crm/assignment-rules/") {
        let id = route_path.trim_start_matches("/api/crm/assignment-rules/");
        let mut payload =
            serde_json::from_str::<serde_json::Value>(&request.body).unwrap_or_default();
        if let Some(object) = payload.as_object_mut() {
            object.insert("id".to_string(), serde_json::Value::String(id.to_string()));
        }
        return handle_api_crm_aux_operation(handle, "crm-assignment-rule-update", payload).await;
    }
    if request.method == "GET" && route_path == "/api/crm/facebook/forms" {
        return handle_api_crm_aux_operation(
            handle,
            "crm-facebook-forms-list",
            serde_json::json!({}),
        )
        .await;
    }
    if request.method == "PATCH" && route_path.starts_with("/api/crm/facebook/forms/") {
        let suffix = route_path.trim_start_matches("/api/crm/facebook/forms/");
        let payload = serde_json::from_str::<serde_json::Value>(&request.body).unwrap_or_default();
        if let Some(id) = suffix.strip_suffix("/toggle-enabled") {
            let enabled = payload
                .get("is_enabled")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            return handle_api_crm_aux_operation(
                handle,
                "crm-facebook-form-toggle",
                serde_json::json!({"form_id": id, "is_enabled": enabled}),
            )
            .await;
        }
        if let Some(id) = suffix.strip_suffix("/branch") {
            let branch_id = payload
                .get("branch_id")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            return handle_api_crm_aux_operation(
                handle,
                "crm-facebook-form-branch",
                serde_json::json!({"form_id": id, "branch_id": branch_id}),
            )
            .await;
        }
    }
    if request.method == "POST" && route_path == "/api/crm/calls/report" {
        return handle_api_crm_calls_report(handle).await;
    }
    if request.method == "GET" && route_path == "/api/crm/calls/download" {
        let file_name = query.get("file").map(String::as_str).unwrap_or("");
        return handle_api_crm_calls_download(handle, file_name).await;
    }
    if request.method == "GET" && route_path == "/api/wxcc/inventory" {
        return handle_api_wxcc_inventory(handle).await;
    }
    if request.method == "GET" && route_path.starts_with("/api/wxcc/users/") {
        let user_id = route_path.trim_start_matches("/api/wxcc/users/");
        return handle_api_wxcc_user_get(handle, user_id).await;
    }
    if request.method == "POST" && route_path == "/api/wxcc/users/update" {
        return handle_api_wxcc_user_update(handle, &request.body).await;
    }
    if request.method == "GET" && route_path == "/api/webex/users" {
        return handle_api_webex_org_users(handle).await;
    }
    if request.method == "GET" && route_path == "/api/webex/licenses" {
        return handle_api_webex_licenses(handle).await;
    }
    if request.method == "GET" && route_path == "/api/webex/locations" {
        return handle_api_webex_locations(handle).await;
    }
    if request.method == "GET" && route_path == "/api/webex/workspaces" {
        return handle_api_webex_workspaces(handle).await;
    }
    if request.method == "GET" && route_path == "/api/webex/places" {
        return handle_api_webex_places(handle).await;
    }
    if request.method == "POST" && route_path == "/api/webex/users/create" {
        return handle_api_webex_user_create(handle, &request.body).await;
    }
    if request.method == "POST" && route_path == "/api/webex/users/update" {
        return handle_api_webex_user_update(handle, &request.body).await;
    }
    if request.method == "POST" && route_path == "/api/webex/users/status" {
        return handle_api_webex_user_status(handle, &request.body).await;
    }
    if request.method == "POST" && route_path == "/api/webex/users/licenses" {
        return handle_api_webex_user_licenses(handle, &request.body).await;
    }
    if request.method == "GET" && route_path == "/api/apps/list" {
        return handle_api_apps_list(handle).await;
    }
    if request.method == "POST" && route_path == "/api/tasks/preview" {
        let values = parse_query_string(&request.body);
        return handle_api_task_preview(handle, &values).await;
    }
    if request.method == "GET" && route_path == "/api/apps/manifest" {
        let app_id = query.get("app_id").map(|s| s.as_str()).unwrap_or("");
        return handle_api_apps_manifest(handle, app_id).await;
    }
    if request.method == "GET" && route_path == "/assets/js/alpine.min.js" {
        return Ok((200, "application/javascript", {
            let script_path = crm_tool::script_manager::ScriptManager::new().get_or_create_script(
                "Runner",
                "alpine.min.js",
                include_str!("../assets/js/alpine.min.js"),
            )?;
            std::fs::read_to_string(&script_path)?
        }));
    }
    if request.method == "GET" && route_path == "/assets/js/crm-manager.js" {
        return Ok((200, "application/javascript", {
            let script_path = crm_tool::script_manager::ScriptManager::new().get_or_create_script(
                "Runner",
                "crm-manager.js",
                include_str!("../assets/js/crm-manager.js"),
            )?;
            std::fs::read_to_string(&script_path)?
        }));
    }
    if request.method == "GET" && route_path == "/assets/js/common.js" {
        return Ok((200, "application/javascript", {
            let script_path = crm_tool::script_manager::ScriptManager::new().get_or_create_script(
                "Runner",
                "common.js",
                include_str!("../assets/js/common.js"),
            )?;
            std::fs::read_to_string(&script_path).with_context(|| {
                format!(
                    "Failed to read managed Runner script: {}",
                    script_path.display()
                )
            })?
        }));
    }
    if request.method == "GET" && route_path == "/assets/js/api.js" {
        return Ok((200, "application/javascript", {
            let script_path = crm_tool::script_manager::ScriptManager::new().get_or_create_script(
                "Runner",
                "api.js",
                include_str!("../assets/js/api.js"),
            )?;
            std::fs::read_to_string(&script_path).with_context(|| {
                format!(
                    "Failed to read managed Runner script: {}",
                    script_path.display()
                )
            })?
        }));
    }
    if request.method == "GET" && route_path == "/assets/js/validation.js" {
        return Ok((200, "application/javascript", {
            let script_path = crm_tool::script_manager::ScriptManager::new().get_or_create_script(
                "Runner",
                "validation.js",
                include_str!("../assets/js/validation.js"),
            )?;
            std::fs::read_to_string(&script_path).with_context(|| {
                format!(
                    "Failed to read managed Runner script: {}",
                    script_path.display()
                )
            })?
        }));
    }
    if request.method == "GET" && route_path == "/assets/js/notifications.js" {
        return Ok((200, "application/javascript", {
            let script_path = crm_tool::script_manager::ScriptManager::new().get_or_create_script(
                "Runner",
                "notifications.js",
                include_str!("../assets/js/notifications.js"),
            )?;
            std::fs::read_to_string(&script_path).with_context(|| {
                format!(
                    "Failed to read managed Runner script: {}",
                    script_path.display()
                )
            })?
        }));
    }
    if request.method == "GET" && route_path == "/assets/js/forms.js" {
        return Ok((200, "application/javascript", {
            let script_path = crm_tool::script_manager::ScriptManager::new().get_or_create_script(
                "Runner",
                "forms.js",
                include_str!("../assets/js/forms.js"),
            )?;
            std::fs::read_to_string(&script_path).with_context(|| {
                format!(
                    "Failed to read managed Runner script: {}",
                    script_path.display()
                )
            })?
        }));
    }

    if is_mutation_route {
        return Ok((
            405,
            "text/plain; charset=utf-8",
            "Method Not Allowed".to_string(),
        ));
    }

    Ok((
        404,
        "text/html; charset=utf-8",
        render_error_page("Not found", route_path),
    ))
}

#[cfg(test)]
mod crm_manager_logging_tests {
    use super::{is_crm_manager_route, redact_crm_manager_log_value};

    #[test]
    fn crm_manager_log_redacts_personal_and_secret_fields() {
        let mut payload = serde_json::json!({
            "user": {"email": "agent@example.com", "display_name": "Agent"},
            "access_token": "secret",
            "status": "ok"
        });
        redact_crm_manager_log_value(&mut payload);
        assert_eq!(payload["user"]["email"], "[REDACTED]");
        assert_eq!(payload["user"]["display_name"], "[REDACTED]");
        assert_eq!(payload["access_token"], "[REDACTED]");
        assert_eq!(payload["status"], "ok");
    }

    #[test]
    fn crm_manager_api_routes_are_logged_without_capturing_other_runner_routes() {
        assert!(is_crm_manager_route("/crm-manager"));
        assert!(is_crm_manager_route("/api/webex/places"));
        assert!(is_crm_manager_route("/api/crm/users"));
        assert!(is_crm_manager_route("/api/wxcc/inventory"));
        assert!(!is_crm_manager_route("/tasks"));
        assert!(!is_crm_manager_route("/api/tasks/preview"));
    }
}
