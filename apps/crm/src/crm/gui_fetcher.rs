use anyhow::{Context, Result};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::Mutex;
use tracing::{debug, info};

use crate::crm::config::AppConfig;

async fn write_crm_api_log(
    method: &str,
    url: &str,
    status: u16,
    duration_ms: u128,
    response_bytes: u64,
) {
    let endpoint = reqwest::Url::parse(url)
        .map(|parsed| parsed.path().to_string())
        .unwrap_or_else(|_| "/".to_string());
    let event = serde_json::json!({
        "timestamp_unix": SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs(),
        "event": "crm_api_request",
        "method": method,
        "endpoint": endpoint,
        "http_status": status,
        "duration_ms": duration_ms,
        "response_bytes": response_bytes
    });
    let _ = tokio::task::spawn_blocking(move || {
        crm_tool::http_diagnostics::write_http_exchange_log("crm", event)
    })
    .await
    .map_err(|error| tracing::error!(%error, "CRM API summary diagnostics task failed"))
    .and_then(|result| {
        result.map_err(|error| tracing::error!(%error, "CRM API summary diagnostics write failed"))
    });
}

const TICKET_PAGE_SIZE: usize = 1000;
const LEAD_PAGE_SIZE: usize = 1000;
// Keep request and response payloads explicit in the shared CRM API log event.
#[allow(clippy::too_many_arguments)]
async fn write_crm_api_payload_log(
    method: &str,
    url: &str,
    status: Option<u16>,
    duration_ms: u128,
    request_body: Option<Value>,
    response_body: Option<Value>,
    outcome: &str,
    error: Option<String>,
) {
    let endpoint = reqwest::Url::parse(url)
        .map(|parsed| parsed.path().to_string())
        .unwrap_or_else(|_| "/".to_string());
    let event = serde_json::json!({
        "event": "http_exchange",
        "method": method,
        "endpoint": endpoint,
        "status": status,
        "duration_ms": duration_ms,
        "outcome": outcome,
        "request_body": request_body,
        "response_body": response_body,
        "error": error
    });
    let _ = tokio::task::spawn_blocking(move || {
        crm_tool::http_diagnostics::write_http_exchange_log("crm", event)
    })
    .await
    .map_err(|error| tracing::error!(%error, "CRM API diagnostics task failed"))
    .and_then(|result| {
        result.map_err(|error| tracing::error!(%error, "CRM API diagnostics write failed"))
    });
}

const USER_PAGE_SIZE: usize = 500;
const MAX_PAGES: usize = 10_000;
const FOLLOW_UP_STATUS_ID: &str = "f38fafc3-bd3f-4dd0-ac6a-09dd7d51b6a0";
const V6_DEFAULT_TICKET_STATUS_IDS: [&str; 3] = [
    "275688a4-df41-4725-ae56-fd2deab9c1c9",
    FOLLOW_UP_STATUS_ID,
    "a1405c6e-50eb-4c65-a1ac-d2142c190bb0",
];
const V6_DEFAULT_LEAD_STATUS_IDS: [&str; 2] = [
    "18475e12-5da6-4680-aa76-6bf94703c0a6",
    "eabeb5a3-b853-40ae-b7b4-927964cc993a",
];
const V6_ALL_TICKET_STATUS_IDS: [&str; 5] = [
    "275688a4-df41-4725-ae56-fd2deab9c1c9",
    FOLLOW_UP_STATUS_ID,
    "a1405c6e-50eb-4c65-a1ac-d2142c190bb0",
    "399a4f01-af8c-4272-8255-a3c9996066bf",
    "46282444-7951-42eb-a27e-b2bc65c53727",
];
const V6_ALL_LEAD_STATUS_IDS: [&str; 2] = [
    "18475e12-5da6-4680-aa76-6bf94703c0a6",
    "eabeb5a3-b853-40ae-b7b4-927964cc993a",
];

#[cfg(test)]
const TICKET_STATUS_IDS: [&str; 5] = [
    "275688a4-df41-4725-ae56-fd2deab9c1c9",
    FOLLOW_UP_STATUS_ID,
    "a1405c6e-50eb-4c65-a1ac-d2142c190bb0",
    "399a4f01-af8c-4272-8255-a3c9996066bf",
    "46282444-7951-42eb-a27e-b2bc65c53727",
];
#[cfg(test)]
const LEAD_STATUS_IDS: [&str; 2] = [
    "18475e12-5da6-4680-aa76-6bf94703c0a6",
    "eabeb5a3-b853-40ae-b7b4-927964cc993a",
];

const LEAD_HEADERS: &[&str] = &[
    "Lead Id",
    "Assignee",
    "Lead Type",
    "Branch",
    "Status",
    "Display ID",
    "Subject",
    "Priority",
    "Contact",
    "Phone",
    "Email",
    "Branch Name",
    "Department",
    "Service Type",
    "Sub Type",
    "Source",
    "Form Name",
    "Campaign",
    "Platform",
    "Team",
    "Agent",
    "Created At",
    "Updated At",
    "Follow Up",
    "Remarks",
];
const USER_HEADERS: &[&str] = &[
    "cognito_username",
    "UserDepartmentName / Team Name",
    "User UUID",
    "Name",
    "Email",
    "Phone",
    "User Status",
    "Type",
    "AD Username",
    "Agent Status",
    "Agent ID",
    "Priline",
    "Access Groups",
    "Teams",
    "Branches",
    "Created At",
    "Updated At",
];

struct GuiFetchContext {
    config: Arc<Mutex<AppConfig>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusOption {
    pub id: String,
    pub name: String,
    pub order: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchOption {
    pub id: String,
    pub name: String,
    pub code: String,
}

impl GuiFetchContext {
    async fn token(&self) -> String {
        let config = self.config.lock().await;
        if !config.id_token.is_empty() {
            config.id_token.clone()
        } else {
            config.access_token.clone()
        }
    }

    async fn refresh_token(
        &self,
        client: &reqwest::Client,
        rejected_token: &str,
    ) -> Result<String> {
        let mut config = self.config.lock().await;
        let cached = if !config.id_token.is_empty() {
            config.id_token.clone()
        } else {
            config.access_token.clone()
        };
        if !cached.is_empty() && cached != rejected_token {
            return Ok(cached);
        }

        config.id_token.clear();
        config.access_token.clear();
        config.access_token_expiry.clear();
        info!("GUI API token expired (401); refreshing Cognito authentication");
        crate::crm::auth::ensure_authenticated(&mut config, client, false)
            .await
            .context("Failed to refresh Cognito token for GUI API request")
    }
}

/// Fetch the complete CRM user inventory and merge agent profiles using the existing
/// authenticated GUI API and pagination implementation.
pub async fn list_crm_users(
    config: Arc<Mutex<AppConfig>>,
    client: &reqwest::Client,
) -> Result<Vec<Value>> {
    let (base_url, account_id, application_id, timezone) = {
        let cfg = config.lock().await;
        (
            cfg.base_url.clone(),
            cfg.account_id.clone(),
            cfg.application_id.clone(),
            cfg.app_timezone_plus_minutes.clone(),
        )
    };
    let context = GuiFetchContext { config };
    let users_query = Vec::new();
    let profiles_query = Vec::new();
    let (users, profiles) = tokio::try_join!(
        fetch_all_pages(
            client,
            &context,
            &base_url,
            &account_id,
            &application_id,
            &timezone,
            "users",
            USER_PAGE_SIZE,
            users_query,
        ),
        fetch_all_pages(
            client,
            &context,
            &base_url,
            &account_id,
            &application_id,
            &timezone,
            "task/ticket/agent-profile",
            USER_PAGE_SIZE,
            profiles_query,
        )
    )
    .context("Failed to fetch CRM users and agent profiles")?;

    Ok(merge_users_and_profiles(users, profiles))
}

/// Create a CRM user using the documented Vault users endpoint.
pub async fn create_crm_user(
    config: Arc<Mutex<AppConfig>>,
    client: &reqwest::Client,
    payload: &Value,
) -> Result<Value> {
    let object = payload
        .as_object()
        .context("CRM user create payload must be an object")?;
    for field in ["first_name", "last_name", "email", "phone"] {
        anyhow::ensure!(
            object
                .get(field)
                .and_then(Value::as_str)
                .is_some_and(|value| !value.trim().is_empty()),
            "CRM user create requires a non-empty {field}"
        );
    }
    anyhow::ensure!(
        object
            .get("crm_access_group_id")
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty()),
        "CRM user create requires a CRM access group"
    );
    let context = GuiFetchContext { config };
    send_gui_json(
        client,
        &context,
        "/medi-crm/vault/v1/users",
        reqwest::Method::POST,
        Some(payload),
        false,
    )
    .await
}

/// Update an existing CRM user. The API accepts partial updates (for example, active status).
pub async fn update_crm_user(
    config: Arc<Mutex<AppConfig>>,
    client: &reqwest::Client,
    id: &str,
    payload: &Value,
) -> Result<Value> {
    validate_crm_api_id(id)?;
    anyhow::ensure!(
        payload.is_object(),
        "CRM user update payload must be an object"
    );
    let context = GuiFetchContext { config };
    send_gui_json(
        client,
        &context,
        &format!("/medi-crm/vault/v1/users/{id}"),
        reqwest::Method::PUT,
        Some(payload),
        false,
    )
    .await
}

/// Create or update a CRM agent profile using the Vault agent-profile endpoint.
pub async fn update_crm_agent_profile(
    config: Arc<Mutex<AppConfig>>,
    client: &reqwest::Client,
    id: &str,
    payload: &Value,
) -> Result<Value> {
    validate_crm_api_id(id)?;
    anyhow::ensure!(
        payload.is_object(),
        "CRM agent profile payload must be an object"
    );
    let context = GuiFetchContext { config };
    send_gui_json(
        client,
        &context,
        &format!("/medi-crm/vault/v1/task/ticket/agent-profile/{id}"),
        reqwest::Method::POST,
        Some(payload),
        false,
    )
    .await
}

/// Load the event names and outcomes used by the stable V6 bulk-call workflow.
pub async fn list_crm_call_event_options(
    config: Arc<Mutex<AppConfig>>,
    client: &reqwest::Client,
) -> Result<Value> {
    let context = GuiFetchContext { config };
    let (names, dropdowns) =
        tokio::try_join!(
        send_gui_json(client, &context,
            "/medi-crm/vault/v1/task/task/action-mapping/get-event-names?is_quick_disposition=true",
            reqwest::Method::GET, None, false),
        send_gui_json(client, &context, "/medi-crm/vault/v1/master/task-drop-down",
            reqwest::Method::GET, None, false)
    )?;
    let mut seen = BTreeSet::new();
    let event_names = names
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let id = item.get("event_name").and_then(Value::as_str)?;
            if id.is_empty() || !seen.insert(id.to_string()) {
                return None;
            }
            let label = item
                .get("display_name")
                .and_then(Value::as_str)
                .map(|name| format!("{name} ({id})"))
                .unwrap_or_else(|| id.to_string());
            Some(serde_json::json!({"id": id, "name": label}))
        })
        .collect::<Vec<_>>();
    let outcome_values = dropdowns
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|group| {
            group.get("name").and_then(Value::as_str) == Some("outcome")
                && group.get("mode").and_then(Value::as_str) == Some("event")
        })
        .and_then(|group| group.get("values"))
        .and_then(Value::as_array);
    let outcomes = outcome_values.into_iter().flatten()
        .filter(|item| item.get("id").and_then(Value::as_str).is_some()
            && item.get("is_active").and_then(Value::as_bool) != Some(false))
        .map(|item| serde_json::json!({
            "id": item.get("id").and_then(Value::as_str).unwrap_or_default(),
            "name": item.get("name").and_then(Value::as_str).or_else(|| item.get("id").and_then(Value::as_str)).unwrap_or_default()
        })).collect::<Vec<_>>();
    Ok(serde_json::json!({"event_names": event_names, "outcomes": outcomes}))
}

/// Apply V6 bulk ticket updates through the authenticated CRM process.
pub async fn bulk_update_crm_tickets(
    config: Arc<Mutex<AppConfig>>,
    client: &reqwest::Client,
    payload: &Value,
) -> Result<Value> {
    let ids = payload
        .get("ids")
        .and_then(Value::as_array)
        .context("Bulk ticket update requires an ids array")?;
    anyhow::ensure!(
        !ids.is_empty() && ids.len() <= 500,
        "Bulk ticket update requires 1-500 IDs"
    );
    let mut clean_ids = Vec::with_capacity(ids.len());
    for value in ids {
        let id = value.as_str().context("Ticket IDs must be strings")?;
        validate_crm_api_id(id)?;
        clean_ids.push(id);
    }
    let status_id = payload
        .get("status_id")
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty());
    let team_id = payload
        .get("assigned_team_id")
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty());
    anyhow::ensure!(
        status_id.is_some() || team_id.is_some(),
        "Select a target status and/or assigned team"
    );
    if let Some(id) = status_id {
        validate_crm_api_id(id)?;
    }
    if let Some(id) = team_id {
        validate_crm_api_id(id)?;
    }
    let mut body = serde_json::json!({"ids": clean_ids});
    if let Some(id) = status_id {
        body["status_id"] = Value::String(id.to_string());
    }
    if let Some(id) = team_id {
        body["assigned_team_id"] = Value::String(id.to_string());
        if payload
            .get("clear_agent_on_team_change")
            .and_then(Value::as_bool)
            .unwrap_or(true)
        {
            body["assigned_user_id"] = Value::Null;
        }
    }
    let context = GuiFetchContext { config };
    send_gui_json(
        client,
        &context,
        "/medi-crm/vault/v1/task/bulk-ticket",
        reqwest::Method::PATCH,
        Some(&body),
        false,
    )
    .await
}

/// Run the stable V6 bulk call workflow in the CRM process (maximum 20 concurrent calls).
pub async fn bulk_update_crm_calls(
    config: Arc<Mutex<AppConfig>>,
    client: &reqwest::Client,
    payload: &Value,
) -> Result<Value> {
    let ids = payload
        .get("ids")
        .and_then(Value::as_array)
        .context("Bulk call update requires an ids array")?;
    anyhow::ensure!(
        !ids.is_empty() && ids.len() <= 10_000,
        "Bulk call update requires 1-10000 IDs"
    );
    let link_contact = payload
        .get("link_contact")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let create_event = payload
        .get("create_event")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let create_missing = payload
        .get("create_if_missing_contact")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    anyhow::ensure!(
        link_contact || create_event,
        "Select at least one call action"
    );
    let event_name = payload
        .get("event_name")
        .and_then(Value::as_str)
        .unwrap_or("consult_new_request");
    let outcome_id = payload
        .get("outcome_id")
        .and_then(Value::as_str)
        .unwrap_or("f5740522-aecc-4913-a404-4fc37c9f7d23");
    if create_event {
        anyhow::ensure!(!event_name.trim().is_empty(), "Event name is required");
        validate_crm_api_id(outcome_id)?;
    }
    if create_missing {
        validate_crm_api_id(
            payload
                .get("gender_id")
                .and_then(Value::as_str)
                .unwrap_or("8bcb4464-c6c5-4bde-a5c9-e5c8b6541823"),
        )?;
        validate_crm_api_id(
            payload
                .get("nationality_id")
                .and_then(Value::as_str)
                .unwrap_or("989dfa4b-0c74-4d33-86c5-69e95b7fc835"),
        )?;
    }
    let first_name = payload
        .get("first_name")
        .and_then(Value::as_str)
        .unwrap_or("Refused")
        .to_string();
    let last_name = payload
        .get("last_name")
        .and_then(Value::as_str)
        .unwrap_or("Refused")
        .to_string();
    let gender_id = payload
        .get("gender_id")
        .and_then(Value::as_str)
        .unwrap_or("8bcb4464-c6c5-4bde-a5c9-e5c8b6541823")
        .to_string();
    let nationality_id = payload
        .get("nationality_id")
        .and_then(Value::as_str)
        .unwrap_or("989dfa4b-0c74-4d33-86c5-69e95b7fc835")
        .to_string();
    let clean_ids = ids
        .iter()
        .map(|value| {
            let id = value
                .as_str()
                .context("Call IDs must be strings")?
                .to_string();
            validate_crm_api_id(&id)?;
            Ok::<String, anyhow::Error>(id)
        })
        .collect::<Result<Vec<_>>>()?;
    let mut pending = clean_ids.into_iter();
    let mut tasks = tokio::task::JoinSet::new();
    let spawn_call = |tasks: &mut tokio::task::JoinSet<(String, Result<Value>)>, id: String| {
        let config = config.clone();
        let client = client.clone();
        let first_name = first_name.clone();
        let last_name = last_name.clone();
        let gender_id = gender_id.clone();
        let nationality_id = nationality_id.clone();
        let event_name = event_name.to_string();
        let outcome_id = outcome_id.to_string();
        tasks.spawn(async move {
            let context = GuiFetchContext { config };
            let result = process_bulk_crm_call(
                &context,
                &client,
                &id,
                link_contact,
                create_missing,
                create_event,
                &first_name,
                &last_name,
                &gender_id,
                &nationality_id,
                &event_name,
                &outcome_id,
            )
            .await;
            (id, result)
        });
    };
    for _ in 0..20 {
        if let Some(id) = pending.next() {
            spawn_call(&mut tasks, id);
        }
    }
    let mut processed = 0usize;
    let mut linked = 0usize;
    let mut events_created = 0usize;
    let mut failed = 0usize;
    let mut errors = Vec::new();
    while let Some(joined) = tasks.join_next().await {
        processed += 1;
        match joined {
            Ok((id, Ok(result))) => {
                linked += if result
                    .get("linked")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    1
                } else {
                    0
                };
                events_created += if result
                    .get("event_created")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    1
                } else {
                    0
                };
                if let Some(error) = result.get("error").and_then(Value::as_str) {
                    failed += 1;
                    errors.push(serde_json::json!({"call_log_id": id, "error": error}));
                }
            }
            Ok((id, Err(error))) => {
                failed += 1;
                errors.push(serde_json::json!({"call_log_id": id, "error": format!("{error:#}")}));
            }
            Err(error) => {
                failed += 1;
                errors.push(serde_json::json!({"error": format!("Call worker failed: {error}")}));
            }
        }
        if let Some(id) = pending.next() {
            spawn_call(&mut tasks, id);
        }
    }
    Ok(serde_json::json!({
        "processed": processed, "linked": linked, "events_created": events_created,
        "failed": failed, "errors": errors
    }))
}

#[allow(clippy::too_many_arguments)]
async fn process_bulk_crm_call(
    context: &GuiFetchContext,
    client: &reqwest::Client,
    call_log_id: &str,
    link_contact: bool,
    create_missing_contact: bool,
    create_event: bool,
    first_name: &str,
    last_name: &str,
    gender_id: &str,
    nationality_id: &str,
    event_name: &str,
    outcome_id: &str,
) -> Result<Value> {
    let detail = send_gui_json(
        client,
        context,
        &format!("/medi-crm/vault/v1/task/call-log/{call_log_id}"),
        reqwest::Method::GET,
        None,
        false,
    )
    .await?;
    let call_data = detail
        .get("data")
        .filter(|value| !value.is_null())
        .cloned()
        .context("Call log not found")?;
    let mut contact_id = call_data
        .get("contact_id")
        .and_then(Value::as_str)
        .or_else(|| call_data.pointer("/contact/id").and_then(Value::as_str))
        .map(str::to_string);
    let is_unlinked = contact_id.is_none()
        && call_data.get("first_name").is_some_and(Value::is_null)
        && call_data.get("last_name").is_some_and(Value::is_null);
    let mut linked = false;
    if link_contact && is_unlinked {
        if let Some(phone) = call_data
            .get("phone")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            let mut url = reqwest::Url::parse("https://crm.invalid/")
                .context("Could not encode contact phone")?;
            url.query_pairs_mut()
                .append_pair("phone", phone)
                .append_pair("offset", "0")
                .append_pair("limit", "20");
            let query = url.query().unwrap_or_default().to_string();
            let lookup = send_gui_json(
                client,
                context,
                &format!("/medi-crm/vault/v1/task/contact?{query}"),
                reqwest::Method::GET,
                None,
                false,
            )
            .await?;
            let matches = lookup.pointer("/data/items").and_then(Value::as_array);
            if let Some(found) = matches.and_then(|items| items.first()) {
                contact_id = found.get("id").and_then(Value::as_str).map(str::to_string);
            } else if create_missing_contact {
                let digits = phone
                    .strip_prefix("+966")
                    .or_else(|| phone.strip_prefix("966"))
                    .unwrap_or(phone)
                    .trim_start_matches('0');
                let country_code = call_data
                    .get("country_code")
                    .and_then(Value::as_str)
                    .unwrap_or("+966");
                let created = send_gui_json(
                    client,
                    context,
                    "/medi-crm/vault/v1/task/contact",
                    reqwest::Method::POST,
                    Some(&serde_json::json!({
                        "first_name": if first_name.trim().is_empty() {"Refused"} else {first_name},
                        "last_name": if last_name.trim().is_empty() {"Refused"} else {last_name},
                        "phone": digits, "gender_id": gender_id, "dob": null,
                        "nationality_id": nationality_id, "email": null, "uhid": null,
                        "country_code": country_code
                    })),
                    false,
                )
                .await?;
                contact_id = created
                    .pointer("/data/id")
                    .or_else(|| created.get("id"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
            }
            if let Some(id) = contact_id.as_deref() {
                validate_crm_api_id(id)?;
                send_gui_json(
                    client,
                    context,
                    &format!("/medi-crm/vault/v1/task/call-log/{call_log_id}"),
                    reqwest::Method::PATCH,
                    Some(&serde_json::json!({"contact_id": id})),
                    false,
                )
                .await?;
                linked = true;
            }
        }
    }
    let mut event_created = false;
    if create_event {
        let events = call_data
            .get("events")
            .and_then(Value::as_array)
            .or_else(|| call_data.get("event").and_then(Value::as_array));
        let has_no_events = events.is_none_or(Vec::is_empty);
        let status = call_data
            .get("call_log_status")
            .and_then(Value::as_str)
            .or_else(|| call_data.pointer("/status/name").and_then(Value::as_str))
            .unwrap_or("");
        if (has_no_events || status == "open") && contact_id.is_some() {
            let branch_id = call_data
                .get("branch_id")
                .and_then(Value::as_str)
                .unwrap_or("f23eb0c9-9c13-4e93-bec4-6f955168a70c");
            send_gui_json(
                client, context, "/medi-crm/vault/v1/task/events", reqwest::Method::POST,
                Some(&serde_json::json!({
                    "contact_id": contact_id, "event_source_id": "e398e515-47c4-41ea-98d3-037467aa602f",
                    "outcome_id": outcome_id, "event_name": event_name, "call_log_id": call_log_id,
                    "create_ticket_lead": false, "branch_id": branch_id
                })), false
            ).await?;
            event_created = true;
        }
    }
    Ok(serde_json::json!({"linked": linked, "event_created": event_created}))
}

pub async fn load_status_options(
    config: Arc<Mutex<AppConfig>>,
    client: &reqwest::Client,
) -> Result<HashMap<String, Vec<StatusOption>>> {
    let context = GuiFetchContext { config };
    load_status_options_with_context(client, &context).await
}

pub async fn load_branch_options(
    config: Arc<Mutex<AppConfig>>,
    client: &reqwest::Client,
) -> Result<Vec<BranchOption>> {
    let context = GuiFetchContext { config };
    load_branch_options_with_context(client, &context).await
}

async fn load_branch_options_with_context(
    client: &reqwest::Client,
    context: &GuiFetchContext,
) -> Result<Vec<BranchOption>> {
    let (base_url, account_id, application_id, timezone) = {
        let cfg = context.config.lock().await;
        (
            cfg.base_url.clone(),
            cfg.account_id.clone(),
            cfg.application_id.clone(),
            cfg.app_timezone_plus_minutes.clone(),
        )
    };
    let url = format!("{}/branches", base_url.trim_end_matches('/'));
    let request_started = Instant::now();
    let mut token = context.token().await;
    let mut response = send_get(
        client,
        &url,
        &[],
        &account_id,
        &application_id,
        &timezone,
        &token,
    )
    .await
    .context("Failed to request CRM branch options")?;
    if response.status() == reqwest::StatusCode::UNAUTHORIZED {
        token = context.refresh_token(client, &token).await?;
        response = send_get(
            client,
            &url,
            &[],
            &account_id,
            &application_id,
            &timezone,
            &token,
        )
        .await
        .context("Failed to retry CRM branch options after token refresh")?;
    }
    let status = response.status();
    let body = response
        .text()
        .await
        .context("Failed to read CRM branches response")?;
    let response_payload = serde_json::from_str::<Value>(&body).ok();
    write_crm_api_payload_log(
        "GET",
        &url,
        Some(status.as_u16()),
        request_started.elapsed().as_millis(),
        None,
        response_payload.clone(),
        if status.is_success() {
            "success"
        } else {
            "http_error"
        },
        (!status.is_success()).then(|| format!("HTTP {}", status)),
    )
    .await;
    if !status.is_success() {
        anyhow::bail!("CRM branches endpoint returned HTTP {}", status);
    }
    let payload: Value =
        serde_json::from_str(&body).context("CRM branches endpoint returned invalid JSON")?;
    if payload.get("statusCode").and_then(Value::as_u64) != Some(200) {
        anyhow::bail!(
            "CRM branches endpoint did not report success: {}",
            payload
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown response")
        );
    }
    parse_branch_options(&payload)
}

fn parse_branch_options(payload: &Value) -> Result<Vec<BranchOption>> {
    let items = payload
        .get("data")
        .and_then(|data| data.get("items"))
        .and_then(Value::as_array)
        .context("CRM branches response is missing data.items[]")?;
    let mut branches = Vec::new();
    let mut seen_ids = HashSet::new();
    for item in items {
        if item.get("is_active").and_then(Value::as_bool) != Some(true) {
            continue;
        }
        let Some(id) = item
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.trim().is_empty())
        else {
            continue;
        };
        let Some(name) = item
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.trim().is_empty())
        else {
            continue;
        };
        if !seen_ids.insert(id.to_string()) {
            continue;
        }
        branches.push(BranchOption {
            id: id.to_string(),
            name: name.to_string(),
            code: item
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        });
    }
    Ok(branches)
}

fn resolve_selected_branch_ids(
    available: &[BranchOption],
    selected_names: &[String],
) -> Result<Vec<String>> {
    let mut resolved = Vec::with_capacity(selected_names.len());
    for selected in selected_names
        .iter()
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
    {
        let branch = available
            .iter()
            .find(|branch| {
                branch.name.eq_ignore_ascii_case(selected)
                    || branch.id.eq_ignore_ascii_case(selected)
                    || (!branch.code.is_empty() && branch.code.eq_ignore_ascii_case(selected))
            })
            .with_context(|| {
                format!(
                    "Selected CRM branch '{}' is no longer available; refresh the Runner form",
                    selected
                )
            })?;
        if !resolved.contains(&branch.id) {
            resolved.push(branch.id.clone());
        }
    }
    Ok(resolved)
}

async fn load_status_options_with_context(
    client: &reqwest::Client,
    context: &GuiFetchContext,
) -> Result<HashMap<String, Vec<StatusOption>>> {
    let (base_url, account_id, application_id, timezone) = {
        let cfg = context.config.lock().await;
        (
            cfg.base_url.clone(),
            cfg.account_id.clone(),
            cfg.application_id.clone(),
            cfg.app_timezone_plus_minutes.clone(),
        )
    };
    let url = format!("{}/master/task-drop-down", base_url.trim_end_matches('/'));
    let request_started = Instant::now();
    let mut token = context.token().await;
    let mut response = send_get(
        client,
        &url,
        &[],
        &account_id,
        &application_id,
        &timezone,
        &token,
    )
    .await
    .context("Failed to request CRM task dropdown options")?;
    if response.status() == reqwest::StatusCode::UNAUTHORIZED {
        token = context.refresh_token(client, &token).await?;
        response = send_get(
            client,
            &url,
            &[],
            &account_id,
            &application_id,
            &timezone,
            &token,
        )
        .await
        .context("Failed to retry CRM task dropdown request after token refresh")?;
    }
    let status = response.status();
    let body = response
        .text()
        .await
        .context("Failed to read CRM task dropdown response")?;
    let response_payload = serde_json::from_str::<Value>(&body).ok();
    write_crm_api_payload_log(
        "GET",
        &url,
        Some(status.as_u16()),
        request_started.elapsed().as_millis(),
        None,
        response_payload.clone(),
        if status.is_success() {
            "success"
        } else {
            "http_error"
        },
        (!status.is_success()).then(|| format!("HTTP {}", status)),
    )
    .await;
    if !status.is_success() {
        anyhow::bail!("CRM task dropdown returned HTTP {}", status);
    }
    let payload: Value =
        serde_json::from_str(&body).context("CRM task dropdown returned invalid JSON")?;
    if payload.get("statusCode").and_then(Value::as_u64) != Some(200) {
        anyhow::bail!(
            "CRM task dropdown did not report success: {}",
            payload
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown response")
        );
    }
    parse_status_options(&payload)
}

fn parse_status_options(payload: &Value) -> Result<HashMap<String, Vec<StatusOption>>> {
    let groups = payload
        .get("data")
        .and_then(Value::as_array)
        .context("CRM task dropdown response is missing data[]")?;

    let ticket_groups = groups
        .iter()
        .filter(|group| {
            group
                .get("name")
                .and_then(Value::as_str)
                .is_some_and(|name| name.eq_ignore_ascii_case("status"))
                && group
                    .get("mode")
                    .and_then(Value::as_str)
                    .is_some_and(|mode| {
                        matches!(
                            mode.to_ascii_lowercase().as_str(),
                            "ticket" | "tickets" | "task"
                        )
                    })
        })
        .collect::<Vec<_>>();

    let lead_groups = groups
        .iter()
        .filter(|group| {
            group
                .get("name")
                .and_then(Value::as_str)
                .is_some_and(|name| name.eq_ignore_ascii_case("status"))
                && group
                    .get("mode")
                    .and_then(Value::as_str)
                    .is_some_and(|mode| mode.eq_ignore_ascii_case("lead"))
        })
        .collect::<Vec<_>>();

    let mut result = HashMap::new();
    for (key, matching_groups) in [("tickets", ticket_groups), ("leads", lead_groups)] {
        let mut values = Vec::new();
        let mut seen_ids = HashSet::new();
        for group in matching_groups {
            let Some(items) = group.get("values").and_then(Value::as_array) else {
                continue;
            };
            for item in items {
                if item.get("is_active").and_then(Value::as_bool) != Some(true) {
                    continue;
                }
                let Some(id) = item
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|id| !id.trim().is_empty())
                else {
                    continue;
                };
                let Some(name) = item
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|name| !name.trim().is_empty())
                else {
                    continue;
                };
                if !seen_ids.insert(id.to_string()) {
                    continue;
                }
                values.push(StatusOption {
                    id: id.to_string(),
                    name: name.to_string(),
                    order: item
                        .get("order")
                        .and_then(Value::as_u64)
                        .unwrap_or(u64::MAX) as usize,
                });
            }
        }
        values.sort_by(|left, right| {
            left.order
                .cmp(&right.order)
                .then_with(|| left.name.cmp(&right.name))
        });
        result.insert(key.to_string(), values);
    }

    Ok(result)
}

fn resolve_selected_status_ids(
    available: &[StatusOption],
    selected_names: &[String],
    report_name: &str,
) -> Result<Vec<String>> {
    if selected_names.is_empty() {
        return Ok(available.iter().map(|status| status.id.clone()).collect());
    }
    let mut resolved = Vec::with_capacity(selected_names.len());
    for selected in selected_names {
        let matched = available
            .iter()
            .find(|status| status.name.eq_ignore_ascii_case(selected.trim()))
            .with_context(|| {
                format!(
                    "Selected {} status '{}' is no longer available; refresh the Runner form",
                    report_name, selected
                )
            })?;
        if !resolved.contains(&matched.id) {
            resolved.push(matched.id.clone());
        }
    }
    Ok(resolved)
}

/// Fetch CRM Manager Ticket or Lead records using the existing GUI API contracts.
/// Active status selection, configured date range, pagination, deduplication, and
/// follow-up ordering are shared with the existing GUI export implementation.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrmRecordFilters {
    #[serde(default)]
    pub from_date: String,
    #[serde(default)]
    pub to_date: String,
    #[serde(default)]
    pub branch_ids: Vec<String>,
    #[serde(default)]
    pub status_ids: Vec<String>,
}

pub async fn list_crm_records(
    config: Arc<Mutex<AppConfig>>,
    client: &reqwest::Client,
    record_type: &str,
) -> Result<Vec<Value>> {
    list_crm_records_with_filters(config, client, record_type, CrmRecordFilters::default()).await
}

pub async fn list_crm_records_with_filters(
    config: Arc<Mutex<AppConfig>>,
    client: &reqwest::Client,
    record_type: &str,
    filters: CrmRecordFilters,
) -> Result<Vec<Value>> {
    let endpoint = match record_type {
        "tickets" => "task/ticket",
        "leads" => "task/lead",
        _ => anyhow::bail!("Unsupported CRM record type"),
    };
    let (base_url, account_id, application_id, timezone) = {
        let cfg = config.lock().await;
        (
            cfg.base_url.clone(),
            cfg.account_id.clone(),
            cfg.application_id.clone(),
            cfg.app_timezone_plus_minutes.clone(),
        )
    };
    let context = GuiFetchContext { config };
    let (allowed_statuses, default_statuses): (&[&str], &[&str]) = if record_type == "tickets" {
        (&V6_ALL_TICKET_STATUS_IDS, &V6_DEFAULT_TICKET_STATUS_IDS)
    } else {
        (&V6_ALL_LEAD_STATUS_IDS, &V6_DEFAULT_LEAD_STATUS_IDS)
    };
    let selected_statuses = if filters.status_ids.is_empty() {
        default_statuses
    } else {
        &[]
    };
    let requested_statuses: Vec<&str> = if filters.status_ids.is_empty() {
        selected_statuses.to_vec()
    } else {
        filters.status_ids.iter().map(String::as_str).collect()
    };
    let mut status_ids = Vec::with_capacity(requested_statuses.len());
    for requested in requested_statuses {
        if !allowed_statuses.contains(&requested) {
            anyhow::bail!("Unsupported {} status ID", record_type);
        }
        if !status_ids
            .iter()
            .any(|selected: &String| selected == requested)
        {
            status_ids.push(requested.to_string());
        }
    }
    let branch_ids = if filters.branch_ids.is_empty() {
        Vec::new()
    } else {
        let available = load_branch_options_with_context(client, &context).await?;
        resolve_selected_branch_ids(&available, &filters.branch_ids)?
    };
    let from_date = filters.from_date;
    let to_date = filters.to_date;
    fetch_all_statuses_for_branches(
        client,
        &context,
        &base_url,
        &account_id,
        &application_id,
        &timezone,
        endpoint,
        if record_type == "tickets" {
            TICKET_PAGE_SIZE
        } else {
            LEAD_PAGE_SIZE
        },
        date_query(&from_date, &to_date),
        &status_ids,
        record_type == "tickets",
        &branch_ids,
    )
    .await
    .with_context(|| format!("Failed to fetch CRM {} records", record_type))
}
const FACEBOOK_FORMS_PATH: &str = "/social-media-dsfhj/vault/v1/facebook/dsfhj/profile-page/forms/100996132720964/4158082397852028";

fn validate_crm_api_id(id: &str) -> Result<()> {
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        anyhow::bail!("Invalid CRM resource ID");
    }
    Ok(())
}

async fn send_gui_json(
    client: &reqwest::Client,
    context: &GuiFetchContext,
    path: &str,
    method: reqwest::Method,
    payload: Option<&Value>,
    social: bool,
) -> Result<Value> {
    let (base_url, account_id, application_id, timezone) = {
        let cfg = context.config.lock().await;
        (
            cfg.base_url.clone(),
            cfg.account_id.clone(),
            cfg.application_id.clone(),
            cfg.app_timezone_plus_minutes.clone(),
        )
    };
    let origin = reqwest::Url::parse(&base_url)
        .context("CRM base_url is invalid")?
        .origin()
        .ascii_serialization();
    let url = format!(
        "{}{}",
        origin,
        if path.starts_with('/') {
            path.to_string()
        } else {
            format!("/{}", path)
        }
    );
    let mut token = context.token().await;
    for attempt in 0..2 {
        let mut request = client
            .request(method.clone(), &url)
            .header("account_id", &account_id)
            .header("app-timezone-plus-minutes", &timezone)
            .header("application_id", &application_id)
            .header("auth-type", "cognito")
            .header("content-type", "application/json")
            .header("accept", "*/*");
        request = if social {
            request
                .header("authorization", &token)
                .header("social_token", "null")
        } else {
            request.bearer_auth(&token)
        };
        if let Some(body) = payload {
            request = request.json(body);
        }
        let started = Instant::now();
        let response = match request.send().await {
            Ok(response) => response,
            Err(error) => {
                write_crm_api_payload_log(
                    method.as_str(),
                    &url,
                    None,
                    started.elapsed().as_millis(),
                    payload.cloned(),
                    None,
                    "transport_error",
                    Some(error.to_string()),
                )
                .await;
                return Err(error).context("CRM GUI API request failed");
            }
        };
        if response.status() == reqwest::StatusCode::UNAUTHORIZED && attempt == 0 {
            token = context.refresh_token(client, &token).await?;
            continue;
        }
        let status = response.status();
        let body = match response.text().await {
            Ok(body) => body,
            Err(error) => {
                write_crm_api_payload_log(
                    method.as_str(),
                    &url,
                    Some(status.as_u16()),
                    started.elapsed().as_millis(),
                    payload.cloned(),
                    None,
                    "response_read_error",
                    Some(error.to_string()),
                )
                .await;
                return Err(error).context("Failed to read CRM GUI API response");
            }
        };
        let response_payload = serde_json::from_str::<Value>(&body).ok();
        write_crm_api_payload_log(
            method.as_str(),
            &url,
            Some(status.as_u16()),
            started.elapsed().as_millis(),
            payload.cloned(),
            response_payload.clone(),
            if status.is_success() {
                "success"
            } else {
                "http_error"
            },
            (!status.is_success()).then(|| format!("HTTP {}", status)),
        )
        .await;
        let parsed = response_payload.context("CRM GUI API returned invalid JSON")?;
        if parsed.get("error").and_then(Value::as_bool) == Some(true)
            || parsed
                .get("statusCode")
                .and_then(Value::as_u64)
                .is_some_and(|code| code >= 400)
        {
            anyhow::bail!(
                "CRM GUI API rejected the request: {}",
                parsed
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown API error")
            );
        }
        write_crm_api_log(
            method.as_str(),
            &url,
            status.as_u16(),
            started.elapsed().as_millis(),
            body.len() as u64,
        )
        .await;
        if !status.is_success() {
            anyhow::bail!("CRM GUI API returned HTTP {}", status);
        }
        return Ok(parsed);
    }
    anyhow::bail!("CRM GUI API authentication retry was exhausted")
}

/// V6 Assignment Rules inventory, preserving the original 200-row offset/limit pagination.
fn extract_master_menu_items(value: &Value) -> Value {
    value
        .get("data")
        .and_then(|data| {
            data.get("items")
                .or_else(|| data.get("rows"))
                .or_else(|| data.get("list"))
        })
        .or_else(|| value.get("items"))
        .or_else(|| value.get("data"))
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()))
}

pub async fn list_crm_master_menus(
    config: Arc<Mutex<AppConfig>>,
    client: &reqwest::Client,
) -> Result<Value> {
    let context = GuiFetchContext { config };
    let paths = [
        "/medi-crm/vault/v1/branches",
        "/medi-crm/vault/v1/teams?limit=15000",
        "/medi-crm/vault/v1/departments",
        "/medi-crm/vault/v1/master/task-type",
        "/medi-crm/vault/v1/master/task-sub-type",
        "/medi-crm/vault/v1/master/task-category",
    ];
    let (branches, teams, departments, types, subtypes, categories) = tokio::try_join!(
        send_gui_json(
            client,
            &context,
            paths[0],
            reqwest::Method::GET,
            None,
            false
        ),
        send_gui_json(
            client,
            &context,
            paths[1],
            reqwest::Method::GET,
            None,
            false
        ),
        send_gui_json(
            client,
            &context,
            paths[2],
            reqwest::Method::GET,
            None,
            false
        ),
        send_gui_json(
            client,
            &context,
            paths[3],
            reqwest::Method::GET,
            None,
            false
        ),
        send_gui_json(
            client,
            &context,
            paths[4],
            reqwest::Method::GET,
            None,
            false
        ),
        send_gui_json(
            client,
            &context,
            paths[5],
            reqwest::Method::GET,
            None,
            false
        ),
    )?;
    Ok(serde_json::json!({
        "branches": extract_master_menu_items(&branches),
        "teams": extract_master_menu_items(&teams),
        "departments": extract_master_menu_items(&departments),
        "types": extract_master_menu_items(&types),
        "subtypes": extract_master_menu_items(&subtypes),
        "categories": extract_master_menu_items(&categories)
    }))
}

pub async fn list_crm_assignment_rules(
    config: Arc<Mutex<AppConfig>>,
    client: &reqwest::Client,
) -> Result<Vec<Value>> {
    let context = GuiFetchContext { config };
    let (base_url, account_id, application_id, timezone) = {
        let cfg = context.config.lock().await;
        (
            cfg.base_url.clone(),
            cfg.account_id.clone(),
            cfg.application_id.clone(),
            cfg.app_timezone_plus_minutes.clone(),
        )
    };
    let mut rules = fetch_all_pages(
        client,
        &context,
        &base_url,
        &account_id,
        &application_id,
        &timezone,
        "assignment-rule-groups",
        200,
        Vec::new(),
    )
    .await?;
    rules.sort_by_key(|rule| rule.get("group_order").and_then(Value::as_i64).unwrap_or(0));
    Ok(rules)
}

pub async fn get_crm_assignment_rule(
    config: Arc<Mutex<AppConfig>>,
    client: &reqwest::Client,
    id: &str,
) -> Result<Value> {
    validate_crm_api_id(id)?;
    let context = GuiFetchContext { config };
    send_gui_json(
        client,
        &context,
        &format!("/medi-crm/vault/v1/assignment-rule-groups/{}", id),
        reqwest::Method::GET,
        None,
        false,
    )
    .await
}

pub async fn create_crm_assignment_rule(
    config: Arc<Mutex<AppConfig>>,
    client: &reqwest::Client,
    payload: &Value,
) -> Result<Value> {
    let context = GuiFetchContext { config };
    send_gui_json(
        client,
        &context,
        "/medi-crm/vault/v1/assignment-rule-groups",
        reqwest::Method::POST,
        Some(payload),
        false,
    )
    .await
}

pub async fn update_crm_assignment_rule(
    config: Arc<Mutex<AppConfig>>,
    client: &reqwest::Client,
    id: &str,
    routes: &Value,
) -> Result<Value> {
    validate_crm_api_id(id)?;
    let context = GuiFetchContext { config };
    send_gui_json(
        client,
        &context,
        &format!("/medi-crm/vault/v1/assignment-rule-groups/{}", id),
        reqwest::Method::PUT,
        Some(routes),
        false,
    )
    .await
}

/// V6 Facebook Forms profile/page lookup and its two PATCH mutations.
pub async fn list_crm_facebook_forms(
    config: Arc<Mutex<AppConfig>>,
    client: &reqwest::Client,
) -> Result<Value> {
    let context = GuiFetchContext { config };
    let response = send_gui_json(
        client,
        &context,
        FACEBOOK_FORMS_PATH,
        reqwest::Method::GET,
        None,
        true,
    )
    .await?;
    let forms = extract_master_menu_items(&response);
    if forms.is_array() {
        Ok(forms)
    } else {
        anyhow::bail!("Facebook Forms response is not an array")
    }
}

pub async fn toggle_crm_facebook_form(
    config: Arc<Mutex<AppConfig>>,
    client: &reqwest::Client,
    form_id: &str,
    enabled: bool,
) -> Result<Value> {
    validate_crm_api_id(form_id)?;
    let context = GuiFetchContext { config };
    let payload = serde_json::json!({"is_enabled": enabled});
    send_gui_json(
        client,
        &context,
        &format!(
            "/social-media-dsfhj/vault/v1/facebook/dsfhj/form/{}/toggle-enabled",
            form_id
        ),
        reqwest::Method::PATCH,
        Some(&payload),
        true,
    )
    .await
}

pub async fn set_crm_facebook_form_branch(
    config: Arc<Mutex<AppConfig>>,
    client: &reqwest::Client,
    form_id: &str,
    branch_id: Option<&str>,
) -> Result<Value> {
    validate_crm_api_id(form_id)?;
    if let Some(id) = branch_id {
        validate_crm_api_id(id)?;
    }
    let context = GuiFetchContext { config };
    let payload = serde_json::json!({"branch_id": branch_id});
    send_gui_json(
        client,
        &context,
        &format!(
            "/social-media-dsfhj/vault/v1/facebook/dsfhj/form/{}/branch",
            form_id
        ),
        reqwest::Method::PATCH,
        Some(&payload),
        true,
    )
    .await
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrmCallFilters {
    #[serde(default)]
    pub from_date: String,
    #[serde(default)]
    pub to_date: String,
    #[serde(default)]
    pub branch_ids: Vec<String>,
    #[serde(default)]
    pub statuses: Vec<String>,
}

/// V6 call-log inventory: fetch every page for each selected status and branch.
pub async fn list_crm_calls(
    config: Arc<Mutex<AppConfig>>,
    client: &reqwest::Client,
    filters: CrmCallFilters,
) -> Result<Vec<Value>> {
    let (base_url, account_id, application_id, timezone) = {
        let cfg = config.lock().await;
        (
            cfg.base_url.clone(),
            cfg.account_id.clone(),
            cfg.application_id.clone(),
            cfg.app_timezone_plus_minutes.clone(),
        )
    };
    let context = GuiFetchContext { config };
    let branches = if filters.branch_ids.is_empty() {
        Vec::new()
    } else {
        let available = load_branch_options_with_context(client, &context).await?;
        resolve_selected_branch_ids(&available, &filters.branch_ids)?
    };
    let statuses = if filters.statuses.is_empty() {
        vec!["open".to_string(), "closed".to_string()]
    } else {
        filters.statuses
    };
    if statuses
        .iter()
        .any(|status| !matches!(status.as_str(), "open" | "closed"))
    {
        anyhow::bail!("Unsupported CRM Calls status");
    }
    let from_date = filters.from_date;
    let to_date = filters.to_date;
    let branch_targets = if branches.is_empty() {
        vec![None]
    } else {
        branches.iter().map(|id| Some(id.as_str())).collect()
    };
    let mut records = Vec::new();
    let mut seen = HashSet::new();
    for status in statuses {
        for branch in &branch_targets {
            let mut query = vec![("status".to_string(), status.clone())];
            if !from_date.is_empty() {
                query.push(("from_date".to_string(), from_date.clone()));
            }
            if !to_date.is_empty() {
                query.push(("to_date".to_string(), to_date.clone()));
            }
            if let Some(id) = branch {
                query.push(("branch_id".to_string(), (*id).to_string()));
            }
            let mut page = fetch_all_pages(
                client,
                &context,
                &base_url,
                &account_id,
                &application_id,
                &timezone,
                "task/call-log",
                10_000,
                query,
            )
            .await
            .with_context(|| format!("Failed to fetch CRM Calls status {}", status))?;
            for item in &mut page {
                if let Some(object) = item.as_object_mut() {
                    object.insert("_queue_status".to_string(), Value::String(status.clone()));
                }
            }
            append_unique_records(&page, &mut records, &mut seen);
        }
    }
    Ok(records)
}

pub async fn fetch_reports(
    config: Arc<Mutex<AppConfig>>,
    client: &reqwest::Client,
    report_types: &[String],
    download_dir: &Path,
    ticket_status_names: &[String],
    lead_status_names: &[String],
    branch_selection: &[String],
) -> Result<Value> {
    if report_types.is_empty() || report_types.iter().any(|item| item == "none") {
        return Ok(Value::Object(Map::new()));
    }

    let (
        base_url,
        account_id,
        application_id,
        timezone,
        from_date,
        to_date,
        download_csv,
        recent_download_window_seconds,
        ticket_page_size,
    ) = {
        let cfg = config.lock().await;
        (
            cfg.base_url.clone(),
            cfg.account_id.clone(),
            cfg.application_id.clone(),
            cfg.app_timezone_plus_minutes.clone(),
            cfg.from_date.clone(),
            cfg.to_date.clone(),
            cfg.download_csv,
            cfg.recent_download_window_seconds,
            cfg.ticket_page_size,
        )
    };
    let selected = |name: &str| {
        report_types
            .iter()
            .any(|requested| requested == "all" || requested == name)
    };
    let context = GuiFetchContext { config };
    let needs_task_data = selected("tickets") || selected("leads");
    let status_options = if needs_task_data {
        load_status_options_with_context(client, &context).await?
    } else {
        HashMap::new()
    };
    let branch_ids = if needs_task_data && !branch_selection.is_empty() {
        let branches = load_branch_options_with_context(client, &context).await?;
        resolve_selected_branch_ids(&branches, branch_selection)?
    } else {
        Vec::new()
    };
    let ticket_status_ids = resolve_selected_status_ids(
        status_options
            .get("tickets")
            .map(Vec::as_slice)
            .unwrap_or(&[]),
        ticket_status_names,
        "Ticket",
    )?;
    let lead_status_ids = resolve_selected_status_ids(
        status_options
            .get("leads")
            .map(Vec::as_slice)
            .unwrap_or(&[]),
        lead_status_names,
        "Lead",
    )?;
    if selected("tickets") && ticket_status_ids.is_empty() {
        anyhow::bail!("No active Ticket statuses were returned by the CRM dropdown");
    }
    if selected("leads") && lead_status_ids.is_empty() {
        anyhow::bail!("No active Lead statuses were returned by the CRM dropdown");
    }
    let mut results = Map::new();

    if selected("tickets") {
        if download_csv
            && branch_ids.is_empty()
            && has_recent_gui_download(
                download_dir,
                &format!("ticket_report_gui_{}_", report_scope(&from_date, &to_date)),
                recent_download_window_seconds,
            )
            .await
        {
            info!("Skipping GUI Tickets: a recent completed GUI export already exists");
            results.insert("tickets".to_string(), serde_json::json!({"skipped": true}));
        } else {
            let tickets = fetch_all_statuses_for_branches(
                client,
                &context,
                &base_url,
                &account_id,
                &application_id,
                &timezone,
                "task/ticket",
                ticket_page_size,
                date_query(&from_date, &to_date),
                &ticket_status_ids,
                true,
                &branch_ids,
            )
            .await
            .context("Failed to fetch GUI Tickets")?;
            info!(
                "GUI API fetched {} ticket records across {} selected branches and selected statuses",
                tickets.len(),
                if branch_ids.is_empty() { "all".to_string() } else { branch_ids.len().to_string() }
            );
            if download_csv {
                write_ticket_csv(download_dir, &tickets, &from_date, &to_date).await?;
            }
            results.insert(
                "tickets".to_string(),
                serde_json::json!({"count": tickets.len()}),
            );
        }
    }

    if selected("leads") {
        if download_csv
            && branch_ids.is_empty()
            && has_recent_gui_download(
                download_dir,
                &format!("lead_report_gui_{}_", report_scope(&from_date, &to_date)),
                recent_download_window_seconds,
            )
            .await
        {
            info!("Skipping GUI Leads: a recent completed GUI export already exists");
            results.insert("leads".to_string(), serde_json::json!({"skipped": true}));
        } else {
            let leads = fetch_all_statuses_for_branches(
                client,
                &context,
                &base_url,
                &account_id,
                &application_id,
                &timezone,
                "task/lead",
                LEAD_PAGE_SIZE,
                date_query(&from_date, &to_date),
                &lead_status_ids,
                false,
                &branch_ids,
            )
            .await
            .context("Failed to fetch GUI Leads")?;
            info!(
                "GUI API fetched {} lead records across {} selected branches and selected statuses",
                leads.len(),
                if branch_ids.is_empty() {
                    "all".to_string()
                } else {
                    branch_ids.len().to_string()
                }
            );
            if download_csv {
                write_lead_csv(download_dir, &leads, &from_date, &to_date).await?;
            }
            results.insert(
                "leads".to_string(),
                serde_json::json!({"count": leads.len()}),
            );
        }
    }

    if selected("users") {
        if download_csv
            && has_recent_gui_download(
                download_dir,
                "users_gui_all_",
                recent_download_window_seconds,
            )
            .await
        {
            info!("Skipping GUI Users: a recent completed GUI export already exists");
            results.insert("users".to_string(), serde_json::json!({"skipped": true}));
        } else {
            let merged = list_crm_users(context.config.clone(), client).await?;
            info!(
                "GUI API fetched and merged {} users with agent profiles",
                merged.len()
            );
            if download_csv {
                write_users_csv(download_dir, &merged).await?;
            }
            results.insert(
                "users".to_string(),
                serde_json::json!({"count": merged.len()}),
            );
        }
    }

    Ok(Value::Object(results))
}

#[allow(clippy::too_many_arguments)]
async fn fetch_all_statuses_for_branches(
    client: &reqwest::Client,
    context: &GuiFetchContext,
    base_url: &str,
    account_id: &str,
    application_id: &str,
    timezone: &str,
    endpoint: &str,
    page_size: usize,
    base_query: Vec<(String, String)>,
    status_ids: &[String],
    sort_follow_up: bool,
    branch_ids: &[String],
) -> Result<Vec<Value>> {
    // V6 sends all selected branch_id values on each status query.
    let mut query = base_query;
    for branch_id in branch_ids {
        append_branch_filter(&mut query, Some(branch_id));
    }
    fetch_all_statuses(
        client,
        context,
        base_url,
        account_id,
        application_id,
        timezone,
        endpoint,
        page_size,
        query,
        status_ids,
        sort_follow_up,
    )
    .await
}

fn append_branch_filter(query: &mut Vec<(String, String)>, branch_id: Option<&str>) {
    if let Some(branch_id) = branch_id.map(str::trim).filter(|id| !id.is_empty()) {
        query.push(("branch_id".to_string(), branch_id.to_string()));
    }
}

fn date_query(from_date: &str, to_date: &str) -> Vec<(String, String)> {
    let mut query = Vec::new();
    if !from_date.trim().is_empty() {
        query.push(("from_date".to_string(), from_date.to_string()));
    }
    if !to_date.trim().is_empty() {
        query.push(("to_date".to_string(), to_date.to_string()));
    }
    query
}

fn pagination_query(limit: usize, offset: usize) -> Vec<(String, String)> {
    vec![
        ("offset".to_string(), offset.to_string()),
        ("limit".to_string(), limit.to_string()),
    ]
}

fn status_query(
    base_query: &[(String, String)],
    status_id: &str,
    sort_follow_up: bool,
) -> Vec<(String, String)> {
    let mut query = base_query.to_vec();
    query.push(("status_id".to_string(), status_id.to_string()));
    if sort_follow_up && status_id == FOLLOW_UP_STATUS_ID {
        query.push(("sort_column".to_string(), "follow_up_date".to_string()));
        query.push(("sort_val".to_string(), "ASC".to_string()));
    }
    query
}

#[allow(clippy::too_many_arguments)]
async fn fetch_all_statuses(
    client: &reqwest::Client,
    context: &GuiFetchContext,
    base_url: &str,
    account_id: &str,
    application_id: &str,
    timezone: &str,
    endpoint: &str,
    page_size: usize,
    base_query: Vec<(String, String)>,
    status_ids: &[String],
    sort_follow_up: bool,
) -> Result<Vec<Value>> {
    let operation_started = Instant::now();
    let mut merged = Vec::new();
    let mut seen_ids = HashSet::new();
    // Keep status requests sequential until per-status timing confirms parallel
    // requests are safe for the CRM API's rate limits and pagination consistency.
    for status_id in status_ids {
        let status_started = Instant::now();
        let query = status_query(&base_query, status_id, sort_follow_up);
        let records = fetch_all_pages(
            client,
            context,
            base_url,
            account_id,
            application_id,
            timezone,
            endpoint,
            page_size,
            query,
        )
        .await
        .with_context(|| format!("Failed to fetch {} status {}", endpoint, status_id))?;
        info!(
            "GUI API completed {} status_id={} records={} elapsed_ms={}",
            endpoint,
            status_id,
            records.len(),
            status_started.elapsed().as_millis()
        );
        let merge_started = Instant::now();
        let records_before_merge = merged.len();
        append_unique_records(&records, &mut merged, &mut seen_ids);
        info!(
            "GUI API merged {} status_id={} fetched_records={} added_records={} merge_elapsed_ms={} status_total_elapsed_ms={}",
            endpoint,
            status_id,
            records.len(),
            merged.len().saturating_sub(records_before_merge),
            merge_started.elapsed().as_millis(),
            status_started.elapsed().as_millis()
        );
    }
    info!(
        "GUI API completed {} statuses={} unique_records={} total_elapsed_ms={}",
        endpoint,
        status_ids.len(),
        merged.len(),
        operation_started.elapsed().as_millis()
    );
    Ok(merged)
}

#[allow(clippy::too_many_arguments)]
async fn fetch_all_pages(
    client: &reqwest::Client,
    context: &GuiFetchContext,
    base_url: &str,
    account_id: &str,
    application_id: &str,
    timezone: &str,
    endpoint: &str,
    page_size: usize,
    base_query: Vec<(String, String)>,
) -> Result<Vec<Value>> {
    anyhow::ensure!(
        page_size > 0,
        "Page size for {} must be greater than zero",
        endpoint
    );
    let url = format!(
        "{}/{}",
        base_url.trim_end_matches('/'),
        endpoint.trim_start_matches('/')
    );

    // The first response tells us the total number of records. When the API
    // reports a total, all remaining pages can be fetched concurrently.
    let first = fetch_gui_page(
        client,
        context,
        &url,
        account_id,
        application_id,
        timezone,
        endpoint,
        page_size,
        &base_query,
        0,
    )
    .await?;
    let first_count = first.0.len();
    let total = first.1;
    let Some(total) = total.filter(|total| *total > first_count) else {
        if first_count < page_size || total.is_some_and(|expected| first_count >= expected) {
            return Ok(first.0);
        }
        // Some API variants omit total. Keep the safe discovery path for
        // those responses because the number of pages cannot be known yet.
        return fetch_remaining_pages_without_total(
            client,
            context,
            &url,
            account_id,
            application_id,
            timezone,
            endpoint,
            page_size,
            base_query,
            first.0,
        )
        .await;
    };

    let page_count = total.div_ceil(page_size);
    anyhow::ensure!(
        page_count <= MAX_PAGES,
        "{} requires {} pages, exceeding the safety limit of {}",
        endpoint,
        page_count,
        MAX_PAGES
    );
    anyhow::ensure!(
        first_count == page_size,
        "{} returned a short first page ({} records) while reporting {} total records",
        endpoint,
        first_count,
        total
    );

    let mut pages = BTreeMap::new();
    pages.insert(0usize, first);

    // Page totals can change while parallel requests are in flight. Reconcile
    // using the largest observed total, fetch newly required pages, and retry
    // pages whose lengths no longer match that total before failing closed.
    let mut stable_total = total;
    let mut pagination_stable = false;
    for reconciliation_round in 0..3 {
        let observed_total = pages
            .values()
            .filter_map(|(_, page_total)| *page_total)
            .max()
            .unwrap_or(stable_total);
        stable_total = stable_total.max(observed_total);
        let required_pages = stable_total.div_ceil(page_size);
        anyhow::ensure!(
            required_pages <= MAX_PAGES,
            "{} requires {} pages after total reconciliation, exceeding the safety limit of {}",
            endpoint,
            required_pages,
            MAX_PAGES
        );

        let missing_pages = (1..required_pages)
            .filter(|page| !pages.contains_key(page))
            .collect::<Vec<_>>();
        if !missing_pages.is_empty() {
            let fetched_pages = futures_util::future::try_join_all(missing_pages.iter().map(|page| {
                let offset = page * page_size;
                fetch_gui_page(
                    client,
                    context,
                    &url,
                    account_id,
                    application_id,
                    timezone,
                    endpoint,
                    page_size,
                    &base_query,
                    offset,
                )
            }))
            .await
            .with_context(|| format!("One or more parallel pages failed for {}", endpoint))?;
            for (page, result) in missing_pages.into_iter().zip(fetched_pages) {
                pages.insert(page, result);
            }
        }

        let latest_total = pages
            .values()
            .filter_map(|(_, page_total)| *page_total)
            .max()
            .unwrap_or(stable_total);
        if latest_total > stable_total {
            stable_total = latest_total;
            continue;
        }

        let invalid_pages = (0..required_pages)
            .filter(|page| {
                pages.get(page).is_none_or(|(items, _)| {
                    !page_matches_reconciled_total(
                        stable_total,
                        page_size,
                        *page,
                        items.len(),
                    )
                })
            })
            .collect::<Vec<_>>();

        if invalid_pages.is_empty() {
            pagination_stable = true;
            break;
        }
        if reconciliation_round == 2 {
            let details = invalid_pages
                .iter()
                .map(|page| {
                    let actual = pages.get(page).map_or(0, |(items, _)| items.len());
                    let expected = expected_page_record_count(stable_total, page_size, *page);
                    format!("page {page}: {actual}/{expected}")
                })
                .collect::<Vec<_>>()
                .join(", ");
            anyhow::bail!(
                "{} pagination remained inconsistent after retries (total={}): {}",
                endpoint,
                stable_total,
                details
            );
        }

        let refreshed = futures_util::future::try_join_all(invalid_pages.iter().map(|page| {
            let offset = page * page_size;
            fetch_gui_page(
                client,
                context,
                &url,
                account_id,
                application_id,
                timezone,
                endpoint,
                page_size,
                &base_query,
                offset,
            )
        }))
        .await
        .with_context(|| format!("Failed to reconcile changing totals for {}", endpoint))?;
        for (page, result) in invalid_pages.into_iter().zip(refreshed) {
            pages.insert(page, result);
        }
    }

    anyhow::ensure!(
        pagination_stable,
        "{} pagination did not reach a stable total after reconciliation",
        endpoint
    );

    let required_pages = stable_total.div_ceil(page_size);
    let mut records = Vec::with_capacity(stable_total);
    let mut seen_ids = HashSet::new();
    let mut fetched = 0usize;
    for page in 0..required_pages {
        let (items, _) = pages
            .get(&page)
            .with_context(|| format!("{} pagination is missing page {}", endpoint, page))?;
        fetched = fetched.saturating_add(items.len());
        append_unique_records(items, &mut records, &mut seen_ids);
    }
    anyhow::ensure!(
        fetched == stable_total && records.len() == stable_total,
        "{} pagination fetched {} raw records and {} unique records but the reconciled total is {}",
        endpoint,
        fetched,
        records.len(),
        stable_total
    );
    info!(
        "GUI API parallel pagination completed {} pages={} fetched={} unique_records={} reconciled_total={}",
        endpoint,
        required_pages,
        fetched,
        records.len(),
        stable_total
    );
    Ok(records)
}

#[allow(clippy::too_many_arguments)]
async fn fetch_remaining_pages_without_total(
    client: &reqwest::Client,
    context: &GuiFetchContext,
    url: &str,
    account_id: &str,
    application_id: &str,
    timezone: &str,
    endpoint: &str,
    page_size: usize,
    base_query: Vec<(String, String)>,
    first_items: Vec<Value>,
) -> Result<Vec<Value>> {
    let mut records = Vec::new();
    let mut seen_ids = HashSet::new();
    append_unique_records(&first_items, &mut records, &mut seen_ids);
    let mut offset = first_items.len();
    let mut pages = 1usize;
    loop {
        if pages >= MAX_PAGES {
            anyhow::bail!(
                "{} exceeded the safety limit of {} pages; refusing to return incomplete data",
                endpoint,
                MAX_PAGES
            );
        }
        let (items, total) = fetch_gui_page(
            client,
            context,
            url,
            account_id,
            application_id,
            timezone,
            endpoint,
            page_size,
            &base_query,
            offset,
        )
        .await?;
        pages += 1;
        let item_count = items.len();
        let fetched = offset.saturating_add(item_count);
        if item_count > 0 {
            append_unique_records(&items, &mut records, &mut seen_ids);
            offset = fetched;
        }
        if page_should_stop(item_count, page_size, fetched, total)
            .with_context(|| format!("Invalid pagination state for {}", endpoint))?
        {
            break;
        }
    }
    Ok(records)
}

#[allow(clippy::too_many_arguments)]
async fn fetch_gui_page(
    client: &reqwest::Client,
    context: &GuiFetchContext,
    url: &str,
    account_id: &str,
    application_id: &str,
    timezone: &str,
    endpoint: &str,
    page_size: usize,
    base_query: &[(String, String)],
    offset: usize,
) -> Result<(Vec<Value>, Option<usize>)> {
    let page_started = Instant::now();
    let mut query = base_query.to_vec();
    query.extend(pagination_query(page_size, offset));

    let request_started = Instant::now();
    let mut token = context.token().await;
    let mut response = send_get(
        client,
        url,
        &query,
        account_id,
        application_id,
        timezone,
        &token,
    )
    .await
    .with_context(|| format!("Request to {} failed at offset {}", endpoint, offset))?;

    if response.status() == reqwest::StatusCode::UNAUTHORIZED {
        token = context.refresh_token(client, &token).await?;
        response = send_get(
            client,
            url,
            &query,
            account_id,
            application_id,
            timezone,
            &token,
        )
        .await
        .with_context(|| format!("Retry request to {} failed at offset {}", endpoint, offset))?;
    }

    let status = response.status();
    let request_elapsed_ms = request_started.elapsed().as_millis();
    let body_started = Instant::now();
    let body = response
        .text()
        .await
        .with_context(|| format!("Failed to read {} response at offset {}", endpoint, offset))?;
    let body_elapsed_ms = body_started.elapsed().as_millis();
    let parse_started = Instant::now();
    let parsed_payload = serde_json::from_str::<Value>(&body);
    let parse_elapsed_ms = parse_started.elapsed().as_millis();

    if !status.is_success() {
        let diagnostics_started = Instant::now();
        write_crm_api_payload_log(
            "GET",
            url,
            Some(status.as_u16()),
            request_started.elapsed().as_millis(),
            Some(serde_json::json!({"query": query, "offset": offset, "limit": page_size})),
            parsed_payload.ok(),
            "http_error",
            Some(format!("HTTP {}", status)),
        )
        .await;
        let diagnostics_elapsed_ms = diagnostics_started.elapsed().as_millis();
        debug!(
            "GUI API {} offset={} limit={} status={} response_bytes={} diagnostics_ms={}",
            endpoint,
            offset,
            page_size,
            status,
            body.len(),
            diagnostics_elapsed_ms
        );
        anyhow::bail!(
            "GUI API {} returned HTTP {} at offset {}",
            endpoint,
            status,
            offset
        );
    }

    let payload: Value = match parsed_payload {
        Ok(payload) => payload,
        Err(error) => {
            let message = format!(
                "Invalid JSON response from {} at offset {}",
                endpoint, offset
            );
            write_crm_api_payload_log(
                "GET",
                url,
                Some(status.as_u16()),
                request_started.elapsed().as_millis(),
                Some(serde_json::json!({"query": query, "offset": offset, "limit": page_size})),
                None,
                "invalid_json",
                Some(message.clone()),
            )
            .await;
            return Err(error).with_context(|| message);
        }
    };

    let extraction_started = Instant::now();
    let extraction = response_items(&payload).with_context(|| {
        format!(
            "{} response at offset {} did not contain a supported items array",
            endpoint, offset
        )
    });
    let (items, total) = match extraction {
        Ok(items) => (
            items.clone(),
            response_total(&payload).filter(|total| *total > 0),
        ),
        Err(error) => {
            write_crm_api_payload_log(
                "GET",
                url,
                Some(status.as_u16()),
                request_started.elapsed().as_millis(),
                Some(serde_json::json!({"query": query, "offset": offset, "limit": page_size})),
                Some(payload.clone()),
                "invalid_response_shape",
                Some(error.to_string()),
            )
            .await;
            return Err(error);
        }
    };
    let extraction_elapsed_ms = extraction_started.elapsed().as_millis();

    // Move the parsed response into diagnostics after extracting the owned
    // records. The diagnostics writer can now omit unchanged schemas without
    // requiring another deep clone of a multi-megabyte JSON tree.
    let diagnostics_started = Instant::now();
    write_crm_api_payload_log(
        "GET",
        url,
        Some(status.as_u16()),
        request_started.elapsed().as_millis(),
        Some(serde_json::json!({"query": query, "offset": offset, "limit": page_size})),
        Some(payload),
        "success",
        None,
    )
    .await;
    let diagnostics_elapsed_ms = diagnostics_started.elapsed().as_millis();

    info!(
        "GUI API page timing {} offset={} limit={} records={} response_bytes={} request_elapsed_ms={} body_read_ms={} json_parse_ms={} diagnostics_ms={} extract_clone_ms={} total_page_ms={}",
        endpoint,
        offset,
        page_size,
        items.len(),
        body.len(),
        request_elapsed_ms,
        body_elapsed_ms,
        parse_elapsed_ms,
        diagnostics_elapsed_ms,
        extraction_elapsed_ms,
        page_started.elapsed().as_millis()
    );
    Ok((items, total))
}

fn page_should_stop(
    item_count: usize,
    page_size: usize,
    fetched: usize,
    total: Option<usize>,
) -> Result<bool> {
    if item_count == 0 {
        if total.is_some_and(|expected| fetched < expected) {
            anyhow::bail!(
                "Pagination ended after {} of {} reported records",
                fetched,
                total.unwrap_or(0)
            );
        }
        return Ok(true);
    }
    if total.is_some_and(|expected| fetched >= expected) {
        return Ok(true);
    }
    if item_count < page_size {
        if total.is_some_and(|expected| fetched < expected) {
            anyhow::bail!(
                "A short page contained {} records after {} of {} reported records",
                item_count,
                fetched,
                total.unwrap_or(0)
            );
        }
        return Ok(true);
    }
    Ok(false)
}

async fn send_get(
    client: &reqwest::Client,
    url: &str,
    query: &[(String, String)],
    account_id: &str,
    application_id: &str,
    timezone: &str,
    token: &str,
) -> Result<reqwest::Response> {
    let started = Instant::now();
    let response = match client
        .get(url)
        .query(query)
        .header("account_id", account_id)
        .header("app-timezone-plus-minutes", timezone)
        .header("application_id", application_id)
        .header("auth-type", "cognito")
        .bearer_auth(token)
        .header("content-type", "application/json")
        .header("accept", "*/*")
        .send()
        .await
    {
        Ok(response) => response,
        Err(error) => {
            write_crm_api_payload_log(
                "GET",
                url,
                None,
                started.elapsed().as_millis(),
                Some(serde_json::json!({"query": query})),
                None,
                "transport_error",
                Some(error.to_string()),
            )
            .await;
            return Err(error).context("GUI API HTTP request failed");
        }
    };
    write_crm_api_log(
        "GET",
        url,
        response.status().as_u16(),
        started.elapsed().as_millis(),
        response.content_length().unwrap_or(0),
    )
    .await;
    Ok(response)
}

fn report_scope(from_date: &str, to_date: &str) -> String {
    let safe = |value: &str| {
        if value.trim().is_empty() {
            "all".to_string()
        } else {
            value
                .chars()
                .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
                .collect::<String>()
        }
    };
    format!("{}_{}", safe(from_date), safe(to_date))
}

async fn has_recent_gui_download(download_dir: &Path, prefix: &str, window_seconds: u64) -> bool {
    if window_seconds == 0 {
        return false;
    }
    let threshold = SystemTime::now()
        .checked_sub(std::time::Duration::from_secs(window_seconds))
        .unwrap_or(UNIX_EPOCH);
    let Ok(mut entries) = tokio::fs::read_dir(download_dir).await else {
        return false;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let Ok(metadata) = entry.metadata().await else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(|name| name.to_string()) else {
            continue;
        };
        if name.starts_with(prefix)
            && name.ends_with(".csv")
            && metadata
                .modified()
                .is_ok_and(|modified| modified >= threshold)
        {
            return true;
        }
    }
    false
}

fn expected_page_record_count(total: usize, page_size: usize, page_index: usize) -> usize {
    total
        .saturating_sub(page_index.saturating_mul(page_size))
        .min(page_size)
}

fn page_matches_reconciled_total(
    total: usize,
    page_size: usize,
    page_index: usize,
    actual_count: usize,
) -> bool {
    page_size > 0
        && page_index < total.div_ceil(page_size)
        && actual_count == expected_page_record_count(total, page_size, page_index)
}

#[cfg(test)]
mod pagination_reconciliation_tests {
    use super::{expected_page_record_count, page_matches_reconciled_total};

    #[test]
    fn recalculates_the_final_page_when_crm_total_changes_during_fetch() {
        assert_eq!(expected_page_record_count(1433, 1000, 1), 433);
        assert_eq!(expected_page_record_count(1434, 1000, 1), 434);
        assert!(page_matches_reconciled_total(1434, 1000, 1, 434));
        assert!(!page_matches_reconciled_total(1434, 1000, 1, 433));
        assert!(!page_matches_reconciled_total(1434, 1000, 2, 0));
    }

    #[test]
    fn page_validation_rejects_invalid_page_sizes_and_out_of_range_pages() {
        assert!(!page_matches_reconciled_total(10, 0, 0, 10));
        assert!(!page_matches_reconciled_total(10, 5, 2, 0));
    }
}

fn append_unique_records(
    items: &[Value],
    records: &mut Vec<Value>,
    seen_ids: &mut HashSet<String>,
) {
    for item in items {
        let id = item
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty());
        if let Some(id) = id {
            if !seen_ids.insert(id.to_string()) {
                continue;
            }
        }
        records.push(item.clone());
    }
}

fn response_items(payload: &Value) -> Option<&Vec<Value>> {
    payload
        .get("data")
        .and_then(|data| {
            data.get("items")
                .or_else(|| data.get("rows"))
                .or_else(|| data.get("list"))
        })
        .and_then(Value::as_array)
        .or_else(|| payload.get("items").and_then(Value::as_array))
        .or_else(|| payload.get("data").and_then(Value::as_array))
        .or_else(|| payload.as_array())
}

fn response_total(payload: &Value) -> Option<usize> {
    payload
        .get("data")
        .and_then(|data| data.get("total"))
        .or_else(|| payload.get("total"))
        .and_then(|value| {
            value
                .as_u64()
                .or_else(|| value.as_str().and_then(|text| text.parse::<u64>().ok()))
        })
        .and_then(|total| usize::try_from(total).ok())
}

fn merge_users_and_profiles(users: Vec<Value>, profiles: Vec<Value>) -> Vec<Value> {
    let mut profiles_by_user: HashMap<String, Value> = HashMap::new();
    let mut profile_order = Vec::new();
    for profile in profiles {
        if let Some(user_id) = profile
            .get("user_id")
            .and_then(Value::as_str)
            .filter(|user_id| !user_id.is_empty())
        {
            let id = user_id.to_string();
            match profiles_by_user.entry(id.clone()) {
                std::collections::hash_map::Entry::Vacant(entry) => {
                    profile_order.push(id);
                    entry.insert(profile);
                }
                std::collections::hash_map::Entry::Occupied(mut entry) => {
                    entry.insert(profile);
                }
            }
        }
    }

    let mut seen_users = HashSet::new();
    let mut merged = Vec::with_capacity(users.len() + profiles_by_user.len());
    for user in users {
        let id = user.get("id").and_then(Value::as_str).unwrap_or("");
        if !id.is_empty() {
            seen_users.insert(id.to_string());
        }
        let profile = profiles_by_user.get(id);
        merged.push(serde_json::json!({
            "user": user,
            "agent_profile": profile
        }));
    }

    for user_id in profile_order {
        if seen_users.contains(&user_id) {
            continue;
        }
        let Some(profile) = profiles_by_user.get(&user_id) else {
            continue;
        };
        let mut user = profile
            .get("user")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        user.insert("id".to_string(), Value::String(user_id));
        if let Some(created_at) = profile.get("created_at") {
            user.insert("created_at".to_string(), created_at.clone());
        }
        if let Some(active) = profile.get("active") {
            user.insert(
                "active".to_string(),
                Value::String(if active.as_bool().unwrap_or(false) {
                    "active".to_string()
                } else {
                    "inactive".to_string()
                }),
            );
        }
        merged.push(serde_json::json!({
            "user": Value::Object(user),
            "agent_profile": profile
        }));
    }
    merged
}

fn nested<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.')
        .try_fold(value, |current, key| current.get(key))
}

fn string_at(value: &Value, paths: &[&str]) -> String {
    for path in paths {
        if let Some(found) = nested(value, path) {
            if let Some(text) = found.as_str() {
                if !text.trim().is_empty() {
                    return text.trim().to_string();
                }
            } else if let Some(number) = found.as_i64() {
                return number.to_string();
            } else if let Some(number) = found.as_u64() {
                return number.to_string();
            } else if let Some(boolean) = found.as_bool() {
                return boolean.to_string();
            }
        }
    }
    String::new()
}

fn person_name(value: &Value, prefix: &str) -> String {
    let first = string_at(value, &[&format!("{}.first_name", prefix)]);
    let last = string_at(value, &[&format!("{}.last_name", prefix)]);
    let name = format!("{} {}", first, last).trim().to_string();
    if name.is_empty() {
        string_at(value, &[&format!("{}.name", prefix)])
    } else {
        name
    }
}

fn phone(value: &Value, prefix: &str) -> String {
    let number_path = if prefix.is_empty() {
        "phone".to_string()
    } else {
        format!("{}.phone", prefix)
    };
    let country_path = if prefix.is_empty() {
        "country_code".to_string()
    } else {
        format!("{}.country_code", prefix)
    };
    let number = string_at(value, &[&number_path]);
    if number.is_empty() {
        return String::new();
    }
    let country = string_at(value, &[&country_path]);
    if country.is_empty() && prefix.is_empty() {
        format!("+966 {}", number)
    } else if country.is_empty() {
        number
    } else if country.starts_with('+') {
        format!("{} {}", country, number)
    } else {
        format!("+{} {}", country, number)
    }
}

fn csv_data<H: AsRef<str>>(headers: &[H], rows: Vec<Vec<String>>) -> Result<Vec<u8>> {
    let mut writer = csv::WriterBuilder::new().from_writer(Vec::new());
    writer.write_record(headers.iter().map(|header| header.as_ref()))?;
    for row in rows {
        writer.write_record(row)?;
    }
    writer.flush()?;
    let mut bytes = writer
        .into_inner()
        .map_err(|error| error.into_error())
        .context("Failed to finalize GUI CSV data")?;
    let mut with_bom = vec![0xEF, 0xBB, 0xBF];
    with_bom.append(&mut bytes);
    Ok(with_bom)
}

async fn write_csv_atomic<H: AsRef<str>>(
    download_dir: &Path,
    prefix: &str,
    scope: &str,
    headers: &[H],
    rows: Vec<Vec<String>>,
) -> Result<()> {
    tokio::fs::create_dir_all(download_dir)
        .await
        .with_context(|| {
            format!(
                "Failed to create download directory {}",
                download_dir.display()
            )
        })?;
    let row_count = rows.len();
    let bytes = csv_data(headers, rows)?;
    let byte_count = bytes.len();
    let filename = format!(
        "{}gui_{}_{}.csv",
        prefix,
        scope,
        jiff::ZonedDateTime::now().strftime("%Y%m%d_%H%M%S_%f")
    );
    let destination = download_dir.join(&filename);
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temporary = download_dir.join(format!(".{}.{}.tmp", filename, nonce));

    let write_result = async {
        use tokio::io::AsyncWriteExt;
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .await
            .with_context(|| format!("Failed to create temporary CSV {}", temporary.display()))?;
        file.write_all(&bytes)
            .await
            .with_context(|| format!("Failed to write temporary CSV {}", temporary.display()))?;
        file.sync_all()
            .await
            .with_context(|| format!("Failed to sync temporary CSV {}", temporary.display()))?;
        drop(file);
        tokio::fs::rename(&temporary, &destination)
            .await
            .with_context(|| format!("Failed to publish CSV {}", destination.display()))?;
        Ok::<(), anyhow::Error>(())
    }
    .await;

    if write_result.is_err() {
        let _ = tokio::fs::remove_file(&temporary).await;
    }
    write_result?;
    info!(
        "Wrote GUI API report: path={}, rows={}, bytes={}",
        destination.display(),
        row_count,
        byte_count
    );
    Ok(())
}

fn flatten_ticket_fields(value: &Value, prefix: &str, fields: &mut BTreeMap<String, String>) {
    match value {
        Value::Object(object) if !object.is_empty() => {
            for (key, child) in object {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                flatten_ticket_fields(child, &path, fields);
            }
        }
        Value::Object(_) | Value::Array(_) => {
            fields.insert(prefix.to_string(), value.to_string());
        }
        Value::String(text) => {
            fields.insert(prefix.to_string(), text.clone());
        }
        Value::Number(number) => {
            fields.insert(prefix.to_string(), number.to_string());
        }
        Value::Bool(boolean) => {
            fields.insert(prefix.to_string(), boolean.to_string());
        }
        Value::Null => {
            fields.insert(prefix.to_string(), String::new());
        }
    }
}

fn ticket_csv_headers_and_rows(tickets: &[Value]) -> (Vec<String>, Vec<Vec<String>>) {
    let flattened: Vec<BTreeMap<String, String>> = tickets
        .iter()
        .map(|ticket| {
            let mut fields = BTreeMap::new();
            flatten_ticket_fields(ticket, "", &mut fields);
            fields
        })
        .collect();

    let extra_headers: BTreeSet<String> = flattened
        .iter()
        .flat_map(|fields| fields.keys())
        .cloned()
        .collect();

    let headers: Vec<String> = extra_headers.iter().cloned().collect();

    let rows = flattened
        .iter()
        .map(|fields| {
            headers
                .iter()
                .map(|header| fields.get(header).cloned().unwrap_or_default())
                .collect()
        })
        .collect();

    (headers, rows)
}

async fn write_ticket_csv(
    download_dir: &Path,
    tickets: &[Value],
    from_date: &str,
    to_date: &str,
) -> Result<()> {
    let (headers, rows) = ticket_csv_headers_and_rows(tickets);
    write_csv_atomic(
        download_dir,
        "ticket_report_",
        &report_scope(from_date, to_date),
        &headers,
        rows,
    )
    .await
}

async fn write_lead_csv(
    download_dir: &Path,
    leads: &[Value],
    from_date: &str,
    to_date: &str,
) -> Result<()> {
    let rows = leads
        .iter()
        .map(|lead| {
            vec![
                string_at(lead, &["id"]),
                string_at(
                    lead,
                    &[
                        "assigned_user.cognito_username",
                        "assigned_user.email",
                        "assigned_user.ad_username",
                    ],
                ),
                string_at(lead, &["type.name", "svc_type.name"]),
                string_at(lead, &["branch.code", "branch.name", "branch_id"]),
                string_at(lead, &["status.name"]),
                string_at(lead, &["display_id"]),
                string_at(lead, &["display_name"]),
                string_at(lead, &["priority.name"]),
                person_name(lead, "contact"),
                phone(lead, "contact"),
                string_at(lead, &["contact.email"]),
                string_at(lead, &["branch.name", "branch_id"]),
                string_at(lead, &["department.name"]),
                string_at(lead, &["svc_type.name"]),
                string_at(lead, &["svc_sub_type.name"]),
                string_at(lead, &["source.name"]),
                string_at(lead, &["meta.form_name", "meta.display_data.form_name"]),
                string_at(
                    lead,
                    &["meta.campaign_name", "meta.display_data.campaign_name"],
                ),
                string_at(lead, &["meta.platform"]),
                string_at(lead, &["assigned_team.name"]),
                person_name(lead, "assigned_user"),
                string_at(lead, &["created_at"]),
                string_at(lead, &["updated_at"]),
                string_at(lead, &["follow_up_date"]),
                string_at(lead, &["remarks"]),
            ]
        })
        .collect();
    write_csv_atomic(
        download_dir,
        "lead_report_",
        &report_scope(from_date, to_date),
        LEAD_HEADERS,
        rows,
    )
    .await
}

async fn write_users_csv(download_dir: &Path, users: &[Value]) -> Result<()> {
    let rows = users
        .iter()
        .map(|entry| {
            let null = Value::Null;
            let user = entry.get("user").unwrap_or(&null);
            let profile = entry.get("agent_profile").unwrap_or(&null);
            let profile_user = profile.get("user").unwrap_or(&null);
            let cognito = string_at(user, &["cognito_username"])
                .if_empty_then(|| string_at(profile_user, &["cognito_username"]));
            let email =
                string_at(user, &["email"]).if_empty_then(|| string_at(profile_user, &["email"]));
            let first = string_at(user, &["first_name"])
                .if_empty_then(|| string_at(profile_user, &["first_name"]));
            let last = string_at(user, &["last_name"])
                .if_empty_then(|| string_at(profile_user, &["last_name"]));
            let full_name = format!("{} {}", first, last).trim().to_string();
            let teams = joined_names(profile_user, "teams", "team.name", "team_id");
            let access_groups = joined_names(
                user,
                "user_accesses",
                "access_group.name",
                "access_group_id",
            );
            let branches =
                joined_names(profile_user, "branch_mappings", "branch.name", "branch_id");
            let active =
                string_at(user, &["active"]).if_empty_then(|| string_at(profile_user, &["active"]));
            let user_phone = phone(user, "").if_empty_then(|| phone(profile_user, ""));
            let agent_active = if profile.is_null() {
                "No Profile".to_string()
            } else if profile
                .get("active")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                "Online".to_string()
            } else {
                "Offline".to_string()
            };
            vec![
                cognito,
                teams.clone(),
                string_at(user, &["id"]).if_empty_then(|| string_at(profile, &["user_id"])),
                if full_name.is_empty() {
                    "-".to_string()
                } else {
                    full_name
                },
                email.if_empty_then(|| string_at(user, &["ad_username"])),
                user_phone,
                active,
                string_at(user, &["type"]),
                string_at(user, &["ad_username"]),
                agent_active,
                string_at(profile, &["agent_id"]),
                string_at(profile, &["priline_number"]),
                access_groups,
                teams,
                branches,
                string_at(user, &["created_at"]),
                string_at(profile, &["updated_at"])
                    .if_empty_then(|| string_at(user, &["updated_at"])),
            ]
        })
        .collect();
    write_csv_atomic(download_dir, "users_", "all", USER_HEADERS, rows).await
}

fn joined_names(value: &Value, array_path: &str, name_path: &str, id_path: &str) -> String {
    let Some(items) = nested(value, array_path).and_then(Value::as_array) else {
        return String::new();
    };
    let names: Vec<String> = items
        .iter()
        .filter_map(|item| {
            let name = string_at(item, &[name_path, id_path]);
            (!name.is_empty()).then_some(name)
        })
        .collect();
    names.join(",")
}

trait EmptyFallback {
    fn if_empty_then(self, fallback: impl FnOnce() -> String) -> String;
}

impl EmptyFallback for String {
    fn if_empty_then(self, fallback: impl FnOnce() -> String) -> String {
        if self.trim().is_empty() {
            fallback()
        } else {
            self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_known_statuses_are_requested_without_branch_filter() {
        assert_eq!(
            TICKET_STATUS_IDS,
            [
                "275688a4-df41-4725-ae56-fd2deab9c1c9",
                "f38fafc3-bd3f-4dd0-ac6a-09dd7d51b6a0",
                "a1405c6e-50eb-4c65-a1ac-d2142c190bb0",
                "399a4f01-af8c-4272-8255-a3c9996066bf",
                "46282444-7951-42eb-a27e-b2bc65c53727",
            ]
        );
        assert_eq!(
            LEAD_STATUS_IDS,
            [
                "18475e12-5da6-4680-aa76-6bf94703c0a6",
                "eabeb5a3-b853-40ae-b7b4-927964cc993a",
            ]
        );

        let base = date_query("2026-01-01", "2026-12-31");
        let ticket_query = status_query(&base, TICKET_STATUS_IDS[4], true);
        assert!(ticket_query.iter().any(|(key, value)| {
            key == "status_id" && value == "46282444-7951-42eb-a27e-b2bc65c53727"
        }));
        assert!(!ticket_query.iter().any(|(key, _)| key == "branch_id"));
    }

    #[test]
    fn branch_filter_is_omitted_when_no_branch_id_is_selected() {
        let mut query = date_query("2026-01-01", "2026-12-31");
        append_branch_filter(&mut query, None);
        append_branch_filter(&mut query, Some(""));
        assert!(!query.iter().any(|(key, _)| key == "branch_id"));
    }

    #[test]
    fn branch_filter_sends_the_selected_branch_id() {
        let mut query = date_query("", "");
        append_branch_filter(&mut query, Some("branch-id-1"));
        assert_eq!(
            query,
            vec![("branch_id".to_string(), "branch-id-1".to_string())]
        );
    }

    #[test]
    fn pagination_stops_only_when_complete_and_rejects_short_incomplete_pages() {
        assert!(page_should_stop(1000, 1000, 1000, Some(1000)).unwrap());
        assert!(!page_should_stop(1000, 1000, 1000, Some(2000)).unwrap());
        assert!(page_should_stop(10, 1000, 10, None).unwrap());
        assert!(page_should_stop(0, 1000, 10, Some(10)).unwrap());
        assert!(page_should_stop(0, 1000, 10, Some(20)).is_err());
        assert!(page_should_stop(10, 1000, 10, Some(20)).is_err());
    }

    #[test]
    fn follow_up_ticket_query_keeps_html_sort_order() {
        let query = status_query(&[], FOLLOW_UP_STATUS_ID, true);
        assert!(query.contains(&("sort_column".to_string(), "follow_up_date".to_string())));
        assert!(query.contains(&("sort_val".to_string(), "ASC".to_string())));
    }

    #[test]
    fn pagination_query_contains_only_offset_and_limit() {
        assert_eq!(
            pagination_query(1000, 2000),
            vec![
                ("offset".to_string(), "2000".to_string()),
                ("limit".to_string(), "1000".to_string())
            ]
        );
    }

    #[test]
    fn response_items_supports_html_api_shape() {
        let payload = serde_json::json!({
            "data": {
                "items": [{"id": "one"}, {"id": "two"}],
                "total": 2
            }
        });
        assert_eq!(response_items(&payload).map(Vec::len), Some(2));
        assert_eq!(response_total(&payload), Some(2));
    }

    #[test]
    fn pagination_deduplication_uses_the_same_helper_as_live_fetches() {
        let items = vec![
            serde_json::json!({"id": "same", "name": "first"}),
            serde_json::json!({"id": "same", "name": "duplicate"}),
            serde_json::json!({"id": "different"}),
            serde_json::json!({"name": "without-id"}),
        ];
        let mut seen = HashSet::new();
        let mut records = Vec::new();
        append_unique_records(&items, &mut records, &mut seen);
        assert_eq!(records.len(), 3);
        assert_eq!(records[0]["name"], "first");
        assert_eq!(records[2]["name"], "without-id");
    }

    #[test]
    fn ticket_csv_preserves_all_api_fields_across_records_without_field_allowlists() {
        let tickets = vec![
            serde_json::json!({
                "id": "ticket-1",
                "created_at": "2026-12-10T08:00:00Z",
                "updated_at": "2026-12-10T09:00:00Z",
                "status": {"name": "open", "id": "status-1"},
                "custom_field": {"code": "A1", "enabled": true},
                "tags": ["urgent", "vip"],
                "assigned_user": {
                    "cognito_username": "agent.one",
                    "id": "user-1",
                    "email": "agent@example.test"
                }
            }),
            serde_json::json!({
                "id": "ticket-2",
                "updated_at": "2026-12-10T10:00:00Z",
                "custom_field": {"code": "B2"}
            }),
        ];

        let (headers, rows) = ticket_csv_headers_and_rows(&tickets);
        let index = |name: &str| headers.iter().position(|header| header == name).unwrap();

        assert!(headers.iter().all(|header| !header.starts_with("Ticket ")));
        assert!(headers.iter().any(|header| header == "updated_at"));
        assert!(headers.iter().any(|header| header == "status.id"));
        assert!(headers
            .iter()
            .any(|header| header == "custom_field.enabled"));
        assert!(headers.iter().any(|header| header == "tags"));
        assert!(headers.iter().any(|header| header == "id"));
        assert!(headers.iter().any(|header| header == "status.name"));
        assert!(headers.iter().any(|header| header == "assigned_user.email"));
        assert_eq!(rows[0][index("updated_at")], "2026-12-10T09:00:00Z");
        assert_eq!(rows[1][index("updated_at")], "2026-12-10T10:00:00Z");
        assert_eq!(rows[0][index("status.id")], "status-1");
        assert_eq!(rows[0][index("custom_field.enabled")], "true");
        assert_eq!(rows[0][index("tags")], r#"["urgent","vip"]"#);
        assert_eq!(rows[1][index("custom_field.enabled")], "");
    }

    #[test]
    fn user_profiles_are_merged_and_orphan_profiles_are_retained() {
        let users = vec![serde_json::json!({"id": "u1", "email": "one@example.test"})];
        let profiles = vec![
            serde_json::json!({"id": "p1", "user_id": "u1", "active": true}),
            serde_json::json!({"id": "p2", "user_id": "u2", "active": false, "user": {"email": "two@example.test"}}),
        ];
        let merged = merge_users_and_profiles(users, profiles);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0]["agent_profile"]["id"], "p1");
        assert_eq!(merged[1]["user"]["id"], "u2");
        assert_eq!(merged[1]["user"]["email"], "two@example.test");
    }
}

#[cfg(test)]
mod status_option_tests {
    use super::{parse_status_options, resolve_selected_status_ids};
    use serde_json::json;

    #[test]
    fn dropdown_statuses_are_active_ordered_and_scoped_by_mode() {
        let payload = json!({
            "statusCode": 200,
            "data": [
                {
                    "name": "call_type",
                    "mode": "call_logs",
                    "values": [{"id":"ignored-call","name":"inbound","order":1,"is_active":true}]
                },
                {
                    "name": "status",
                    "mode": "call_logs",
                    "values": [{"id":"call-log-open","name":"open","order":1,"is_active":true}]
                },
                {
                    "name": "status",
                    "mode": "ticket",
                    "values": [
                        {"id":"ticket-2","name":"closed","order":2,"is_active":true},
                        {"id":"ticket-off","name":"disabled","order":3,"is_active":false},
                        {"id":"ticket-1","name":"open","order":1,"is_active":true}
                    ]
                },
                {
                    "name": "status",
                    "mode": "lead",
                    "values": [
                        {"id":"lead-2","name":"follow-up","order":2,"is_active":true},
                        {"id":"lead-1","name":"new","order":1,"is_active":true}
                    ]
                }
            ]
        });
        let options = parse_status_options(&payload).unwrap();
        let tickets = options.get("tickets").unwrap();
        assert_eq!(
            tickets
                .iter()
                .map(|item| item.name.as_str())
                .collect::<Vec<_>>(),
            vec!["open", "closed"]
        );
        assert_eq!(
            tickets
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            vec!["ticket-1", "ticket-2"]
        );
        let leads = options.get("leads").unwrap();
        assert_eq!(
            leads
                .iter()
                .map(|item| item.name.as_str())
                .collect::<Vec<_>>(),
            vec!["new", "follow-up"]
        );
    }

    #[test]
    fn branch_parser_keeps_only_active_unique_branches_with_ids_and_names() {
        let payload = json!({
            "statusCode": 200,
            "data": {"items": [
                {"id":"branch-1","name":"DSFMC-Nuzha","code":"nzh","is_active":true},
                {"id":"branch-2","name":"DSFMC-Basateen","code":"bst","is_active":true},
                {"id":"branch-off","name":"Inactive","code":"off","is_active":false},
                {"name":"Missing ID","is_active":true},
                {"id":"branch-1","name":"Duplicate","is_active":true}
            ]}
        });
        let branches = super::parse_branch_options(&payload).unwrap();
        assert_eq!(branches.len(), 2);
        assert_eq!(branches[0].id, "branch-1");
        assert_eq!(branches[0].name, "DSFMC-Nuzha");
        assert_eq!(branches[0].code, "nzh");
    }

    #[test]
    fn selected_branch_resolves_name_id_or_code_and_empty_means_no_filter() {
        let branches = vec![
            super::BranchOption {
                id: "branch-1".to_string(),
                name: "DSFMC-Nuzha".to_string(),
                code: "nzh".to_string(),
            },
            super::BranchOption {
                id: "branch-2".to_string(),
                name: "DSFMC-Basateen".to_string(),
                code: "bst".to_string(),
            },
        ];
        assert_eq!(
            super::resolve_selected_branch_ids(&branches, &["DSFMC-Nuzha".to_string()]).unwrap(),
            vec!["branch-1".to_string()]
        );
        assert_eq!(
            super::resolve_selected_branch_ids(
                &branches,
                &[
                    "nzh".to_string(),
                    "DSFMC-Basateen".to_string(),
                    "branch-1".to_string()
                ],
            )
            .unwrap(),
            vec!["branch-1".to_string(), "branch-2".to_string()]
        );
        assert!(super::resolve_selected_branch_ids(&branches, &["missing".to_string()]).is_err());
        assert!(super::resolve_selected_branch_ids(&branches, &[])
            .unwrap()
            .is_empty());
    }

    #[test]
    fn selected_status_names_resolve_only_the_requested_ids() {
        let payload = json!({
            "statusCode": 200,
            "data": [{
                "name": "status",
                "mode": "lead",
                "values": [
                    {"id":"lead-1","name":"new","order":1,"is_active":true},
                    {"id":"lead-2","name":"follow-up","order":2,"is_active":true}
                ]
            }]
        });
        let options = parse_status_options(&payload).unwrap();
        let selected = resolve_selected_status_ids(
            options.get("leads").unwrap(),
            &["Follow-up".to_string()],
            "Lead",
        )
        .unwrap();
        assert_eq!(selected, vec!["lead-2"]);
    }
}
