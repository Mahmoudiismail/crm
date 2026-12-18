#![allow(unused_imports)]
use super::handlers::*;
use super::helpers::*;
use super::templates::*;
use super::HttpRequest;
use crate::runner::config::*;
use crate::runner::engine::*;
use anyhow::{Context, Result};
use chrono::{Local, Utc};
use std::collections::HashMap;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tracing::{error, info};

pub async fn route_request(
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
