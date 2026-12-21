use anyhow::{Context, Result};
use jiff::{civil::Date, ToSpan};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::fmt::Write;
use std::path::Path;
use std::sync::Arc;
use std::time::{Instant, SystemTime};
use tokio::fs;
use tracing::{debug, error, info, trace};

use crate::crm::config::AppConfig;

// Keep source request/response fields explicit for diagnostic traceability.
#[allow(clippy::too_many_arguments)]
async fn log_crm_source_exchange(
    method: &str,
    endpoint: &str,
    status: Option<u16>,
    started: Instant,
    request_body: Option<Value>,
    response_body: Option<Value>,
    response_bytes: Option<usize>,
    outcome: &str,
    error: Option<String>,
) {
    let event = serde_json::json!({
        "event": "http_exchange",
        "method": method,
        "endpoint": endpoint,
        "status": status,
        "duration_ms": started.elapsed().as_millis(),
        "request_body": request_body,
        "response_body": response_body,
        "response_bytes": response_bytes,
        "outcome": outcome,
        "error": error
    });
    let _ = tokio::task::spawn_blocking(move || {
        crm_tool::http_diagnostics::write_http_exchange_log("crm", event)
    })
    .await
    .map_err(|error| tracing::error!(%error, "CRM source diagnostics task failed"))
    .and_then(|result| {
        result.map_err(|error| tracing::error!(%error, "CRM source diagnostics write failed"))
    });
}

#[derive(Debug, Deserialize)]
struct IncompleteReservationItem {
    id: String,
}

#[derive(Debug, Deserialize)]
struct IncompleteReservationData {
    items: Vec<IncompleteReservationItem>,
}

#[derive(Debug, Deserialize)]
struct IncompleteReservationResponse {
    data: IncompleteReservationData,
}

#[derive(Debug, Serialize)]
struct BulkTicketPayload<'a> {
    status_id: &'a str,
    ids: Vec<String>,
}

// ──────────────────────────────────────────────────────────────
// Fetch Context Context
// ──────────────────────────────────────────────────────────────

use tokio::sync::Mutex;

struct FetchContext {
    config: Arc<Mutex<AppConfig>>,
}

impl FetchContext {
    async fn get_valid_token_or_refresh(
        &self,
        client: &reqwest::Client,
        current_invalid_token: &str,
    ) -> Result<String> {
        let mut cfg = self.config.lock().await;
        let token_in_cfg = if !cfg.id_token.is_empty() {
            cfg.id_token.clone()
        } else {
            cfg.access_token.clone()
        };
        if !token_in_cfg.is_empty() && token_in_cfg != current_invalid_token {
            return Ok(token_in_cfg);
        }

        // Invalidate current cached token strings explicitly before attempting a fresh login
        cfg.id_token.clear();
        cfg.access_token.clear();
        cfg.access_token_expiry.clear();
        tracing::info!("Token expired (401), performing Cognito SRP authentication...");
        let new_token = crate::crm::auth::ensure_authenticated(&mut cfg, client, false)
            .await
            .context("Failed to refresh token after 401 Unauthorized")?;
        Ok(new_token)
    }
}

async fn process_users_base64_payload(
    value: &Value,
    report_key: &str,
    download_dir: &Path,
    download_csv: bool,
) -> Result<()> {
    if !download_csv {
        return Ok(());
    }

    if let Some(payload) = value.get("base64_data").and_then(Value::as_str) {
        crate::crm::downloader::process_base64_payload(payload, report_key, download_dir)
            .await
            .with_context(|| format!("Failed to process {} Base64 payload", report_key))?;
    }

    Ok(())
}

async fn finish_fetch_and_downloads<T>(
    task_result: Result<T>,
    download_processor: tokio::task::JoinHandle<Result<()>>,
) -> Result<T> {
    // Always join the processor before propagating a report-fetch error.
    let download_result = download_processor.await;
    let task_result = task_result?;

    match download_result {
        Ok(Ok(())) => Ok(task_result),
        Ok(Err(e)) => Err(e).context("A download failed"),
        Err(e) => Err(e).context("Download processor panicked"),
    }
}

// ──────────────────────────────────────────────────────────────
// Report definitions
// ──────────────────────────────────────────────────────────────

struct ReportDef {
    key: &'static str,
    endpoint: &'static str,
    extra_params: &'static [(&'static str, &'static str)],
}

fn report_defs() -> &'static [ReportDef] {
    &[
        ReportDef {
            key: "tickets",
            endpoint: "task/download-ticket-data",
            extra_params: &[("type", "ticket_report")],
        },
        ReportDef {
            key: "calls",
            endpoint: "task/download-call-log-data",
            extra_params: &[],
        },
        ReportDef {
            key: "leads",
            endpoint: "task/download-lead-data",
            extra_params: &[("type", "lead_report")],
        },
        ReportDef {
            key: "users",
            endpoint: "users/download-user-data",
            extra_params: &[],
        },
        ReportDef {
            key: "incomplete_reservation",
            endpoint: "task/bulk-ticket",
            extra_params: &[],
        },
    ]
}

// ──────────────────────────────────────────────────────────────
// Public API
// ──────────────────────────────────────────────────────────────

/// Initiates concurrent API requests to generate and download CRM reports.
///
/// This function coordinates the fetching of requested report types (e.g., tickets, calls, leads).
/// It handles network retry logic natively. If the CRM API responds with a file size error
/// (e.g., `Failed to generate signed url...`), the fetcher will dynamically split the requested
/// date range into smaller chunks and recursively fetch them concurrently.
///
/// Once a signed URL is successfully resolved from the API, it immediately spawns an asynchronous
/// task to begin downloading the payload to the local disk.
///
/// # Returns
/// A JSON structure containing diagnostic results and the downloaded file paths.
pub async fn fetch_reports(
    config_mutex: Arc<tokio::sync::Mutex<AppConfig>>,
    client: &reqwest::Client,
    report_type: Vec<String>,
    download_dir: &Path,
    ticket_status_names: &[String],
    lead_status_names: &[String],
    branch_selection: &[String],
) -> Result<Value> {
    if report_type.is_empty() || report_type.iter().any(|report| report == "none") {
        return Ok(Value::Object(serde_json::Map::new()));
    }

    let gui_enabled = config_mutex.lock().await.gui;
    if !gui_enabled {
        return fetch_reports_legacy(config_mutex, client, report_type, download_dir).await;
    }

    let gui_types = if report_type.iter().any(|report| report == "all") {
        vec!["all".to_string()]
    } else {
        report_type
            .iter()
            .filter(|report| matches!(report.as_str(), "tickets" | "leads" | "users"))
            .cloned()
            .collect::<Vec<_>>()
    };
    let legacy_types = if report_type.iter().any(|report| report == "all") {
        vec!["calls".to_string(), "incomplete_reservation".to_string()]
    } else {
        report_type
            .iter()
            .filter(|report| matches!(report.as_str(), "calls" | "incomplete_reservation"))
            .cloned()
            .collect::<Vec<_>>()
    };

    let mut combined = crate::crm::gui_fetcher::fetch_reports(
        config_mutex.clone(),
        client,
        &gui_types,
        download_dir,
        ticket_status_names,
        lead_status_names,
        branch_selection,
    )
    .await?;

    if !legacy_types.is_empty() {
        let legacy =
            fetch_reports_legacy(config_mutex.clone(), client, legacy_types, download_dir).await?;
        if let (Value::Object(target), Value::Object(source)) = (&mut combined, legacy) {
            target.extend(source);
        }
    } else {
        let retention_days = { config_mutex.lock().await.retention_days };
        if let Some(days) = retention_days {
            if days > 0 {
                cleanup_old_reports(download_dir, days).await;
            }
        }
    }

    Ok(combined)
}

async fn fetch_reports_legacy(
    config_mutex: Arc<tokio::sync::Mutex<AppConfig>>,
    client: &reqwest::Client,
    report_type: Vec<String>,
    download_dir: &Path,
) -> Result<Value> {
    let mut results = serde_json::Map::new();

    if report_type.is_empty() || report_type.iter().any(|r| r == "none") {
        info!("Report type is 'none', skipping all fetches");
        return Ok(Value::Object(results));
    }

    let (download_tx, download_rx) = tokio::sync::mpsc::unbounded_channel::<DownloadTask>();

    // Spawn a background task to process downloads concurrently (limit 6)
    let download_processor = tokio::spawn(async move {
        let stream = futures_util::stream::unfold(download_rx, |mut rx| async {
            rx.recv().await.map(|item| (item, rx))
        });
        stream
            .map(Ok)
            .try_for_each_concurrent(6, |task: DownloadTask| async move {
                let current_url = task.url.clone();
                let mut download_success = false;

                for attempt in 1..=3 {
                    match crate::crm::downloader::download_csv(
                        &task.client,
                        &current_url,
                        &task.report_key,
                        &task.dir,
                    )
                    .await
                    {
                        Ok(_) => {
                            download_success = true;
                            break;
                        }
                        Err(e) => {
                            tracing::warn!(
                                "Download attempt {} for {} failed: {:#}",
                                attempt,
                                task.report_key,
                                e
                            );
                        }
                    }
                }

                if !download_success {
                    info!(
                        "Failed to download {} after 3 attempts, requesting fresh URL",
                        task.report_key
                    );
                    let ep_refs: Vec<(&str, &str)> = task
                        .extra_params
                        .iter()
                        .map(|(k, v)| (k.as_str(), v.as_str()))
                        .collect();
                    let params = FetchParams {
                        base_url: &task.base_url,
                        email: &task.email,
                        account_id: &task.account_id,
                        application_id: &task.application_id,
                        tz: &task.tz,
                        extra_params: &ep_refs,
                    };

                    let value = fetch_single(
                        &task.client,
                        &task.token,
                        &task.endpoint,
                        &task.from_date,
                        &task.to_date,
                        &params,
                        task.context_opt.clone(),
                    )
                    .await?;

                    let mut fresh_urls = Vec::new();
                    extract_urls_for_key(&task.key_prefix, &value, &mut fresh_urls);

                    let fresh_url = fresh_urls
                        .into_iter()
                        .find(|(k, _)| k == &task.report_key)
                        .map(|(_, u)| u);

                    if let Some(url) = fresh_url {
                        let mut fresh_success = false;
                        for attempt in 1..=3 {
                            match crate::crm::downloader::download_csv(
                                &task.client,
                                &url,
                                &task.report_key,
                                &task.dir,
                            )
                            .await
                            {
                                Ok(_) => {
                                    fresh_success = true;
                                    break;
                                }
                                Err(e) => {
                                    tracing::warn!(
                                        "Fresh URL download attempt {} for {} failed: {:#}",
                                        attempt,
                                        task.report_key,
                                        e
                                    );
                                }
                            }
                        }
                        if !fresh_success {
                            anyhow::bail!("Failed to download fresh URL for {}", task.report_key);
                        }
                    } else {
                        anyhow::bail!("Fresh URL did not contain {}", task.report_key);
                    }
                }

                Ok::<(), anyhow::Error>(())
            })
            .await
    });

    let defs = report_defs();
    let preexisting_report_files = snapshot_report_files(download_dir).await;

    let should_fetch = |key: &str| -> bool { report_type.iter().any(|r| r == "all" || r == key) };

    // Build task list using Futures so we can process them with buffer_unordered
    let mut futures: Vec<BoxFuture<'static, Result<(String, Value)>>> = Vec::new();

    let context = Arc::new(FetchContext {
        config: config_mutex.clone(),
    });

    let (
        base_url,
        email,
        account_id,
        application_id,
        tz,
        calls_from_date,
        to_date,
        from_date,
        download_csv,
        incomplete_reservation_limit,
        report_date_range_days,
        recent_download_window_seconds,
        retention_days,
        initial_token,
    ) = {
        let cfg = config_mutex.lock().await;
        let t = if !cfg.id_token.is_empty() {
            cfg.id_token.clone()
        } else {
            cfg.access_token.clone()
        };
        (
            cfg.base_url.clone(),
            cfg.email.clone(),
            cfg.account_id.clone(),
            cfg.application_id.clone(),
            cfg.app_timezone_plus_minutes.clone(),
            cfg.calls_from_date.clone(),
            cfg.to_date.clone(),
            cfg.from_date.clone(),
            cfg.download_csv,
            cfg.incomplete_reservation_limit,
            cfg.report_date_range_days,
            cfg.recent_download_window_seconds,
            cfg.retention_days,
            t,
        )
    };
    let token = initial_token;

    for def in defs {
        trace!("Checking report definition: {}", def.key);
        if !should_fetch(def.key) {
            trace!("Skipping report '{}' per report_type filter", def.key);
            continue;
        }

        let prefix = match def.key {
            "tickets" => "ticket_report_",
            "calls" => "call_logs_",
            "leads" => "lead_report_",
            "users" => "users_",
            _ => "",
        };

        if !prefix.is_empty() && recent_download_window_seconds > 0 && download_csv {
            let recent_complete = if def.key == "users" {
                has_recent_download(download_dir, prefix, recent_download_window_seconds).await
            } else {
                let marker_from = if def.key == "calls" && from_date.is_empty() {
                    calls_from_date.as_str()
                } else {
                    from_date.as_str()
                };
                has_recent_completion_marker(
                    download_dir,
                    def.key,
                    marker_from,
                    &to_date,
                    recent_download_window_seconds,
                )
                .await
            };
            if recent_complete {
                info!("Skipping fetch for '{}': a complete recent report for the same date range exists", def.key);
                continue;
            }
        }

        trace!("Preparing to fetch report: {}", def.key);
        let endpoint = def.endpoint;
        let extra = def.extra_params;

        if def.key == "calls" {
            // Call logs: resolve date range
            let start_date = if !from_date.is_empty() {
                from_date.clone()
            } else {
                calls_from_date.clone()
            };

            let client = client.clone();
            let context = Arc::clone(&context);
            let base_url = base_url.clone();
            let _email = email.clone();
            let account_id = account_id.clone();
            let application_id = application_id.clone();
            let tz = tz.clone();
            let token = token.clone();
            let to_date_val = to_date.clone();

            let download_dir = download_dir.to_path_buf();
            let download_tx = download_tx.clone();

            futures.push(
                async move {
                    let key = def.key.to_string();
                    let params = FetchParams {
                        base_url: &base_url,
                        email: &_email,
                        account_id: &account_id,
                        application_id: &application_id,
                        tz: &tz,
                        extra_params: extra,
                    };
                    let v = fetch_with_signed_url_split(
                        &client,
                        &token,
                        endpoint,
                        &start_date,
                        &to_date_val,
                        report_date_range_days,
                        &params,
                        download_csv,
                        Some(&download_dir),
                        &key,
                        download_tx,
                        Some(context.clone()),
                    )
                    .await?;
                    Ok((key, v))
                }
                .boxed(),
            );
        } else if def.key == "users" {
            // Users report: direct GET request, no dates, returns Base64 CSV
            let client = client.clone();
            let context = Arc::clone(&context);
            let base_url = base_url.clone();
            let _email = email.clone();
            let account_id = account_id.clone();
            let application_id = application_id.clone();
            let tz = tz.clone();
            let token = token.clone();
            let key = def.key.to_string();

            let download_dir = download_dir.to_path_buf();

            futures.push(
                async move {
                    let params = FetchParams {
                        base_url: &base_url,
                        email: &_email,
                        account_id: &account_id,
                        application_id: &application_id,
                        tz: &tz,
                        extra_params: extra,
                    };

                    let v = fetch_users_report(
                        &client,
                        &token,
                        endpoint,
                        &params,
                        Some(context.clone()),
                    )
                    .await?;

                    process_users_base64_payload(&v, &key, &download_dir, download_csv).await?;

                    Ok((key, v))
                }
                .boxed(),
            );
        } else if def.key == "incomplete_reservation" {
            // Incomplete Reservation task: fetches tickets and bulk-updates them
            let client = client.clone();
            let context = Arc::clone(&context);
            let base_url = base_url.clone();
            let _email = email.clone();
            let account_id = account_id.clone();
            let application_id = application_id.clone();
            let tz = tz.clone();
            let token = token.clone();
            let key = def.key.to_string();
            let limit = incomplete_reservation_limit;

            futures.push(
                async move {
                    let v = fetch_and_update_incomplete_reservations(
                        &client,
                        &token,
                        &base_url,
                        &account_id,
                        &application_id,
                        &tz,
                        limit,
                        Some(context.clone()),
                    )
                    .await?;
                    Ok((key, v))
                }
                .boxed(),
            );
        } else {
            // Tickets / Leads: try the full range first, then split if the
            // backend refuses to generate a signed URL for a large file.
            let client = client.clone();
            let context = Arc::clone(&context);
            let base_url = base_url.clone();
            let _email = email.clone();
            let account_id = account_id.clone();
            let application_id = application_id.clone();
            let tz = tz.clone();
            let token = token.clone();
            let from_date = from_date.clone();
            let to_date = to_date.clone();
            let key = def.key.to_string();

            let download_dir = download_dir.to_path_buf();
            let download_tx = download_tx.clone();

            futures.push(
                async move {
                    let params = FetchParams {
                        base_url: &base_url,
                        email: &_email,
                        account_id: &account_id,
                        application_id: &application_id,
                        tz: &tz,
                        extra_params: extra,
                    };
                    let v = fetch_with_signed_url_split(
                        &client,
                        &token,
                        endpoint,
                        &from_date,
                        &to_date,
                        report_date_range_days,
                        &params,
                        download_csv,
                        Some(&download_dir),
                        &key,
                        download_tx,
                        Some(context.clone()),
                    )
                    .await?;
                    Ok((key, v))
                }
                .boxed(),
            );
        }
    }

    // Drop the sender so the download_processor can finish when all downloads are queued
    drop(download_tx);

    // Process up to 4 concurrent top-level fetch streams. Preserve the result until
    // the download processor has finished, even when a fetch future fails.
    let task_results = futures_util::stream::iter(futures)
        .buffer_unordered(4)
        .try_collect::<Vec<(String, Value)>>()
        .await;

    let task_results = finish_fetch_and_downloads(task_results, download_processor).await?;

    // A completion marker is written only after every requested fetch and download
    // has succeeded. A partial run therefore cannot suppress a later retry.
    if download_csv && recent_download_window_seconds > 0 {
        for report_key in ["tickets", "calls", "leads"] {
            if !should_fetch(report_key) {
                continue;
            }
            let succeeded = task_results
                .iter()
                .any(|(key, value)| key == report_key && value.get("error").is_none());
            if !succeeded {
                continue;
            }
            let prefix = match report_key {
                "tickets" => "ticket_report_",
                "calls" => "call_logs_",
                "leads" => "lead_report_",
                _ => unreachable!(),
            };
            let current_files = snapshot_report_files(download_dir).await;
            let created_files: Vec<String> = current_files
                .difference(&preexisting_report_files)
                .filter(|name| name.starts_with(prefix) && name.ends_with(".csv"))
                .cloned()
                .collect();
            if !created_files.is_empty() {
                let marker_from = if report_key == "calls" && from_date.is_empty() {
                    calls_from_date.as_str()
                } else {
                    from_date.as_str()
                };
                write_completion_marker(
                    download_dir,
                    report_key,
                    marker_from,
                    &to_date,
                    &created_files,
                )
                .await?;
            }
        }
    }

    if let Some(days) = retention_days {
        if days > 0 {
            trace!(
                "Running retention cleanup for CRM reports older than {} days",
                days
            );
            cleanup_old_reports(download_dir, days).await;
        }
    }

    // Assemble results
    let mut calls_array: Vec<Value> = Vec::new();

    for (key, value) in task_results {
        if key.starts_with("calls_") {
            calls_array.push(value);
        } else {
            results.insert(key, value);
        }
    }

    if !calls_array.is_empty() || should_fetch("calls") {
        results.insert("calls".into(), Value::Array(calls_array));
    }

    Ok(Value::Object(results))
}

async fn fetch_users_report(
    client: &reqwest::Client,
    token: &str,
    endpoint: &str,
    params: &FetchParams<'_>,
    context_opt: Option<Arc<FetchContext>>,
) -> Result<Value> {
    let url = format!("{}/{}", params.base_url.trim_end_matches('/'), endpoint);

    info!("Fetching {} ...", endpoint);
    let start_time = std::time::Instant::now();

    let mut current_token = token.to_string();
    let mut resp = match client
        .get(&url)
        .header("account_id", params.account_id)
        .header("app-timezone-plus-minutes", params.tz)
        .header("application_id", params.application_id)
        .header("auth-type", "cognito")
        .header("authorization", format!("Bearer {}", current_token))
        .header("content-type", "application/json")
        .header("accept", "*/*")
        .send()
        .await
    {
        Ok(response) => response,
        Err(error) => {
            log_crm_source_exchange(
                "GET",
                endpoint,
                None,
                start_time,
                None,
                None,
                None,
                "transport_error",
                Some(error.to_string()),
            )
            .await;
            return Err(error).with_context(|| format!("HTTP request to {} failed", endpoint));
        }
    };

    if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
        if let Some(ctx) = context_opt.as_ref() {
            let new_token = ctx
                .get_valid_token_or_refresh(client, &current_token)
                .await?;
            current_token = new_token;
            resp = match client
                .get(&url)
                .header("account_id", params.account_id)
                .header("app-timezone-plus-minutes", params.tz)
                .header("application_id", params.application_id)
                .header("auth-type", "cognito")
                .header("authorization", format!("Bearer {}", current_token))
                .header("content-type", "application/json")
                .header("accept", "*/*")
                .send()
                .await
            {
                Ok(response) => response,
                Err(error) => {
                    log_crm_source_exchange(
                        "GET",
                        endpoint,
                        None,
                        start_time,
                        None,
                        None,
                        None,
                        "transport_error_after_auth_retry",
                        Some(error.to_string()),
                    )
                    .await;
                    return Err(error)
                        .with_context(|| format!("Retry HTTP request to {} failed", endpoint));
                }
            };
        }
    }
    let status = resp.status();
    let body = resp
        .text()
        .await
        .with_context(|| format!("Failed to read response body from {}", endpoint))?;
    log_crm_source_exchange(
        "GET",
        endpoint,
        Some(status.as_u16()),
        start_time,
        None,
        Some(Value::String(body.clone())),
        Some(body.len()),
        if status.is_success() {
            "success"
        } else {
            "http_error"
        },
        (!status.is_success()).then(|| format!("HTTP {}", status)),
    )
    .await;

    if !status.is_success() {
        anyhow::bail!("{} returned HTTP {}", endpoint, status);
    }

    let duration = start_time.elapsed();
    info!("Request to {} completed in {:?}", endpoint, duration);

    if body.is_empty() {
        anyhow::bail!("{} HTTP response is empty", endpoint);
    }

    // The endpoint returns Base64 encoded payload directly.
    Ok(serde_json::json!({
        "base64_data": body
    }))
}

fn incomplete_reservation_url(base_url: &str, limit: u32, status_id: &str) -> String {
    let mut url = format!(
        "{}task/ticket?offset=0&limit={}&status_id={}&event_name=incomplete_reservation",
        base_url, limit, status_id
    );
    if status_id == "f38fafc3-bd3f-4dd0-ac6a-09dd7d51b6a0" {
        url.push_str("&sort_column=follow_up_date&sort_val=ASC");
    }
    url
}

#[allow(clippy::too_many_arguments)]
async fn fetch_and_update_incomplete_reservations(
    client: &reqwest::Client,
    token: &str,
    base_url: &str,
    account_id: &str,
    application_id: &str,
    tz: &str,
    limit: u32,
    context_opt: Option<Arc<FetchContext>>,
) -> Result<Value> {
    let mut all_ids = Vec::new();
    let status_ids = [
        "275688a4-df41-4725-ae56-fd2deab9c1c9",
        "f38fafc3-bd3f-4dd0-ac6a-09dd7d51b6a0",
    ];

    for status_id in status_ids {
        let url = incomplete_reservation_url(base_url, limit, status_id);

        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert("accept", reqwest::header::HeaderValue::from_static("*/*"));
        headers.insert(
            "account_id",
            reqwest::header::HeaderValue::from_str(account_id)?,
        );
        headers.insert(
            "application_id",
            reqwest::header::HeaderValue::from_str(application_id)?,
        );
        headers.insert(
            "app-timezone-plus-minutes",
            reqwest::header::HeaderValue::from_str(tz)?,
        );
        headers.insert(
            "auth-type",
            reqwest::header::HeaderValue::from_static("cognito"),
        );
        headers.insert(
            reqwest::header::AUTHORIZATION,
            reqwest::header::HeaderValue::from_str(&format!("Bearer {}", token))?,
        );
        headers.insert(
            reqwest::header::CONTENT_TYPE,
            reqwest::header::HeaderValue::from_static("application/json"),
        );
        if status_id == "f38fafc3-bd3f-4dd0-ac6a-09dd7d51b6a0" {
            headers.insert(
                "x-app-activity",
                reqwest::header::HeaderValue::from_static("skip"),
            );
        }

        debug!(
            "GET {} - headers: {}",
            url,
            format_redacted_headers(&headers)
        );

        let request_started = Instant::now();
        let mut current_token = token.to_string();
        let mut res = client.get(&url).headers(headers.clone()).send().await?;

        if res.status() == reqwest::StatusCode::UNAUTHORIZED {
            if let Some(ctx) = context_opt.as_ref() {
                let new_token = ctx
                    .get_valid_token_or_refresh(client, &current_token)
                    .await?;
                current_token = new_token;
                let mut retry_headers = headers.clone();
                retry_headers.insert(
                    reqwest::header::AUTHORIZATION,
                    reqwest::header::HeaderValue::from_str(&format!("Bearer {}", current_token))?,
                );
                res = client.get(&url).headers(retry_headers).send().await?;
            }
        }

        let status = res.status();
        let text: String = res.text().await?;
        let response_payload = serde_json::from_str::<Value>(&text).ok();
        log_crm_source_exchange(
            "GET",
            &url,
            Some(status.as_u16()),
            request_started,
            None,
            response_payload,
            Some(text.len()),
            if status.is_success() {
                "success"
            } else {
                "http_error"
            },
            (!status.is_success()).then(|| format!("HTTP {}", status)),
        )
        .await;
        if !status.is_success() {
            anyhow::bail!("GET {} failed with status {}", url, status);
        }
        let parsed: IncompleteReservationResponse =
            serde_json::from_str(&text).with_context(|| {
                format!(
                    "Failed to parse incomplete-reservation response from {}",
                    url
                )
            })?;

        for item in parsed.data.items {
            all_ids.push(item.id);
        }
    }

    if all_ids.is_empty() {
        info!("No incomplete reservations found. Skipping PATCH request.");
        return Ok(serde_json::json!({
            "statusCode": 200,
            "message": "success - no items to update"
        }));
    }

    info!("Found {} incomplete reservations to update.", all_ids.len());

    let patch_endpoint = "task/bulk-ticket";
    let patch_url = format!("{}{}", base_url, patch_endpoint);

    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("accept", reqwest::header::HeaderValue::from_static("*/*"));
    headers.insert(
        "account_id",
        reqwest::header::HeaderValue::from_str(account_id)?,
    );
    headers.insert(
        "application_id",
        reqwest::header::HeaderValue::from_str(application_id)?,
    );
    headers.insert(
        "app-timezone-plus-minutes",
        reqwest::header::HeaderValue::from_str(tz)?,
    );
    headers.insert(
        "auth-type",
        reqwest::header::HeaderValue::from_static("cognito"),
    );
    headers.insert(
        reqwest::header::AUTHORIZATION,
        reqwest::header::HeaderValue::from_str(&format!("Bearer {}", token))?,
    );
    headers.insert(
        reqwest::header::CONTENT_TYPE,
        reqwest::header::HeaderValue::from_static("application/json"),
    );

    let payload = BulkTicketPayload {
        status_id: "46282444-7951-42eb-a27e-b2bc65c53727",
        ids: all_ids,
    };

    let ticket_count = payload.ids.len();
    let payload_str = serde_json::to_string(&payload)?;

    // Ticket IDs are operational data; never copy the full PATCH body into persistent logs.
    debug!(
        "PATCH {} - headers: {}, ticket_count: {} (request body omitted)",
        patch_url,
        format_redacted_headers(&headers),
        ticket_count
    );

    let patch_started = Instant::now();
    let mut res = client
        .patch(&patch_url)
        .headers(headers.clone())
        .body(payload_str.clone())
        .send()
        .await?;

    if res.status() == reqwest::StatusCode::UNAUTHORIZED {
        if let Some(ctx) = context_opt.as_ref() {
            let new_token = ctx.get_valid_token_or_refresh(client, token).await?;
            let current_token = new_token;
            let mut retry_headers = headers.clone();
            retry_headers.insert(
                reqwest::header::AUTHORIZATION,
                reqwest::header::HeaderValue::from_str(&format!("Bearer {}", current_token))?,
            );
            res = client
                .patch(&patch_url)
                .headers(retry_headers)
                .body(payload_str.clone())
                .send()
                .await?;
        }
    }

    let patch_status = res.status();
    let text = res.text().await?;
    let response_payload = serde_json::from_str::<Value>(&text).ok();
    log_crm_source_exchange(
        "PATCH",
        patch_endpoint,
        Some(patch_status.as_u16()),
        patch_started,
        serde_json::from_str::<Value>(&payload_str).ok(),
        response_payload.clone(),
        Some(text.len()),
        if patch_status.is_success() {
            "success"
        } else {
            "http_error"
        },
        (!patch_status.is_success()).then(|| format!("HTTP {}", patch_status)),
    )
    .await;
    if !patch_status.is_success() {
        anyhow::bail!(
            "PATCH {} failed with status {}",
            patch_endpoint,
            patch_status
        );
    }
    let parsed: Value = response_payload.context("Bulk-update response was not valid JSON")?;

    Ok(parsed)
}

#[cfg(test)]
mod incomplete_reservation_tests {
    use super::*;

    #[test]
    fn incomplete_reservation_urls_match_both_observed_get_requests() {
        let base = "https://crm.fakeeh.care/medi-crm/vault/v1/";
        assert_eq!(
            incomplete_reservation_url(base, 100, "275688a4-df41-4725-ae56-fd2deab9c1c9"),
            "https://crm.fakeeh.care/medi-crm/vault/v1/task/ticket?offset=0&limit=100&status_id=275688a4-df41-4725-ae56-fd2deab9c1c9&event_name=incomplete_reservation"
        );
        assert_eq!(
            incomplete_reservation_url(base, 100, "f38fafc3-bd3f-4dd0-ac6a-09dd7d51b6a0"),
            "https://crm.fakeeh.care/medi-crm/vault/v1/task/ticket?offset=0&limit=100&status_id=f38fafc3-bd3f-4dd0-ac6a-09dd7d51b6a0&event_name=incomplete_reservation&sort_column=follow_up_date&sort_val=ASC"
        );
    }

    #[test]
    fn incomplete_reservation_bulk_payload_contains_target_status_and_ids() {
        let payload = BulkTicketPayload {
            status_id: "46282444-7951-42eb-a27e-b2bc65c53727",
            ids: vec!["ticket-1".to_string(), "ticket-2".to_string()],
        };
        let value = serde_json::to_value(payload).unwrap();
        assert_eq!(value["status_id"], "46282444-7951-42eb-a27e-b2bc65c53727");
        assert_eq!(value["ids"], serde_json::json!(["ticket-1", "ticket-2"]));
    }
}

// ──────────────────────────────────────────────────────────────
// Single report fetch
// ──────────────────────────────────────────────────────────────

struct DownloadTask {
    client: reqwest::Client,
    url: String,
    report_key: String,
    dir: std::path::PathBuf,
    token: String,
    endpoint: String,
    from_date: String,
    to_date: String,
    base_url: String,
    email: String,
    account_id: String,
    application_id: String,
    tz: String,
    extra_params: Vec<(String, String)>,
    context_opt: Option<Arc<FetchContext>>,
    key_prefix: String,
}

struct FetchParams<'a> {
    base_url: &'a str,
    email: &'a str,
    account_id: &'a str,
    application_id: &'a str,
    tz: &'a str,
    extra_params: &'a [(&'a str, &'a str)],
}

use futures_util::future::BoxFuture;
use futures_util::stream::StreamExt;
use futures_util::FutureExt;
use futures_util::TryStreamExt;

#[allow(clippy::too_many_arguments)]
async fn fetch_with_signed_url_split(
    client: &reqwest::Client,
    token: &str,
    endpoint: &str,
    from_date: &str,
    to_date: &str,
    max_range_days: u32,
    params: &FetchParams<'_>,
    download_csv: bool,
    download_dir: Option<&Path>,
    key_prefix: &str,
    download_tx: tokio::sync::mpsc::UnboundedSender<DownloadTask>,
    context_opt: Option<Arc<FetchContext>>,
) -> Result<Value> {
    // A positive configured limit creates fixed-size inclusive date windows.
    // Zero preserves server-first behavior; recursive fallback still applies.
    let ranges = if max_range_days == 0 {
        vec![(from_date.to_string(), to_date.to_string())]
    } else {
        split_by_days(from_date, to_date, max_range_days)?
    };
    let total_ranges = ranges.len();

    info!(
        "Trying full requested range for {} [{} to {}] before any date splitting",
        endpoint, from_date, to_date
    );

    let mut completed = Vec::new();
    let mut failures = Vec::new();

    // Collect the range result before returning so recursive split failures retain
    // their date-range context.
    let range_results =
        futures_util::stream::iter(ranges.into_iter().map(|(range_from, range_to)| {
            let client = client.clone();
            let token = token.to_string();
            let endpoint = endpoint.to_string();
            let base_url = params.base_url.to_string();
            let email = params.email.to_string();
            let account_id = params.account_id.to_string();
            let application_id = params.application_id.to_string();
            let tz = params.tz.to_string();
            let extra_params = params
                .extra_params
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            let download_dir = download_dir.map(|d| d.to_path_buf());
            let key_prefix = key_prefix.to_string();
            let download_tx = download_tx.clone();
            let context_opt = context_opt.clone();

            async move {
                let result = fetch_recursive(
                    client,
                    token,
                    endpoint,
                    range_from.clone(),
                    range_to.clone(),
                    base_url,
                    email,
                    account_id,
                    application_id,
                    tz,
                    extra_params,
                    download_csv,
                    download_dir,
                    key_prefix,
                    download_tx,
                    context_opt,
                )
                .await;
                (range_from, range_to, result)
            }
        }))
        .buffer_unordered(3)
        .collect::<Vec<_>>()
        .await;

    for (range_from, range_to, result) in range_results {
        match result {
            Ok(mut batch_results) => completed.append(&mut batch_results),
            Err(err) => {
                error!(
                    "{} [{} to {}] failed after recursive retries: {:#}",
                    endpoint, range_from, range_to, err
                );
                failures.push(format!("[{} to {}]: {:#}", range_from, range_to, err));
            }
        }
    }

    if !failures.is_empty() {
        anyhow::bail!(
            "{} failed to fetch {} of {} initial date ranges: {}",
            endpoint,
            failures.len(),
            total_ranges,
            failures.join("; ")
        );
    }

    completed.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    if completed.len() > 1 {
        Ok(Value::Array(
            completed.into_iter().map(|(_, _, value)| value).collect(),
        ))
    } else {
        completed
            .pop()
            .map(|(_, _, value)| value)
            .context("No report fetch result was produced")
    }
}

#[allow(clippy::too_many_arguments)]
fn fetch_recursive(
    client: reqwest::Client,
    token: String,
    endpoint: String,
    from_date: String,
    to_date: String,
    base_url: String,
    email: String,
    account_id: String,
    application_id: String,
    tz: String,
    extra_params: Vec<(String, String)>,
    download_csv: bool,
    download_dir: Option<std::path::PathBuf>,
    key_prefix: String,
    download_tx: tokio::sync::mpsc::UnboundedSender<DownloadTask>,
    context_opt: Option<Arc<FetchContext>>,
) -> BoxFuture<'static, Result<Vec<(String, String, Value)>>> {
    async move {
        let ep_refs: Vec<(&str, &str)> = extra_params.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let params = FetchParams {
            base_url: &base_url,
            email: &email,
            account_id: &account_id,
            application_id: &application_id,
            tz: &tz,
            extra_params: &ep_refs,
        };

        let result = fetch_single(&client, &token, &endpoint, &from_date, &to_date, &params, context_opt.clone()).await;

        match result {
            Ok(value) => {
                if download_csv {
                    if let Some(dir) = &download_dir {
                        let mut urls = Vec::new();
                        extract_urls_for_key(&key_prefix, &value, &mut urls);
                        for (k, url) in urls {
                            let task = DownloadTask {
                                client: client.clone(),
                                url,
                                report_key: k,
                                dir: dir.clone(),
                                token: token.clone(),
                                endpoint: endpoint.clone(),
                                from_date: from_date.clone(),
                                to_date: to_date.clone(),
                                base_url: base_url.clone(),
                                email: email.clone(),
                                account_id: account_id.clone(),
                                application_id: application_id.clone(),
                                tz: tz.clone(),
                                extra_params: extra_params.clone(),
                                context_opt: context_opt.clone(),
                                key_prefix: key_prefix.clone(),
                            };
                            download_tx.send(task).context(
                                "Download worker channel closed while queueing report download",
                            )?;
                        }
                    }
                }

                Ok(vec![(from_date, to_date, value)])
            }
            Err(err) if is_signed_url_generation_failure(&err) => {
                if let Some((left, right)) = split_range_in_half(&from_date, &to_date)? {
                    info!(
                        "{} [{} to {}] failed to generate signed URL; retrying concurrently as [{} to {}] and [{} to {}]",
                        endpoint, from_date, to_date, left.0, left.1, right.0, right.1
                    );

                    let left_fut = fetch_recursive(
                        client.clone(),
                        token.clone(),
                        endpoint.clone(),
                        left.0.clone(),
                        left.1.clone(),
                        base_url.clone(),
                        email.clone(),
                        account_id.clone(),
                        application_id.clone(),
                        tz.clone(),
                        extra_params.clone(),
                        download_csv,
                        download_dir.clone(),
                        key_prefix.clone(),
                        download_tx.clone(),
                        context_opt.clone(),
                    );

                    let right_fut = fetch_recursive(
                        client,
                        token,
                        endpoint,
                        right.0.clone(),
                        right.1.clone(),
                        base_url,
                        email,
                        account_id,
                        application_id,
                        tz,
                        extra_params,
                        download_csv,
                        download_dir,
                        key_prefix,
                        download_tx,
                        context_opt.clone(),
                    );

                    // Concurrently fetch both halves using tokio::spawn for true parallel execution
                    let left_handle = tokio::spawn(left_fut);
                    let right_handle = tokio::spawn(right_fut);

                    let (left_res, right_res) = tokio::join!(left_handle, right_handle);

                    let mut combined = left_res.context("Left half task panicked")??;
                    combined.extend(right_res.context("Right half task panicked")??);

                    Ok(combined)
                } else {
                    Err(err).with_context(|| {
                        format!(
                            "{} failed to generate a signed URL for single-day range {}",
                            endpoint, from_date
                        )
                    })
                }
            }
            Err(err) => Err(err),
        }
    }
    .boxed()
}

async fn fetch_single(
    client: &reqwest::Client,
    token: &str,
    endpoint: &str,
    from_date: &str,
    to_date: &str,
    params: &FetchParams<'_>,
    context_opt: Option<Arc<FetchContext>>,
) -> Result<Value> {
    let url = format!("{}/{}", params.base_url.trim_end_matches('/'), endpoint);

    let mut query: Vec<(&str, &str)> = vec![
        ("from_date", from_date),
        ("to_date", to_date),
        ("email", params.email),
    ];
    for (k, v) in params.extra_params {
        query.push((*k, *v));
    }

    info!("Fetching {} [{} to {}]...", endpoint, from_date, to_date);

    let request_started = Instant::now();
    let mut current_token = token.to_string();
    let mut resp = match client
        .get(&url)
        .query(&query)
        .header("account_id", params.account_id)
        .header("app-timezone-plus-minutes", params.tz)
        .header("application_id", params.application_id)
        .header("auth-type", "cognito")
        .header("authorization", format!("Bearer {}", current_token))
        .header("content-type", "application/json")
        .header("accept", "*/*")
        .send()
        .await
    {
        Ok(response) => response,
        Err(error) => {
            log_crm_source_exchange(
                "GET",
                endpoint,
                None,
                request_started,
                Some(serde_json::json!({"query": query})),
                None,
                None,
                "transport_error",
                Some(error.to_string()),
            )
            .await;
            return Err(error).with_context(|| format!("HTTP request to {} failed", endpoint));
        }
    };

    if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
        if let Some(ctx) = context_opt.as_ref() {
            let new_token = ctx
                .get_valid_token_or_refresh(client, &current_token)
                .await?;
            current_token = new_token;
            resp = match client
                .get(&url)
                .query(&query)
                .header("account_id", params.account_id)
                .header("app-timezone-plus-minutes", params.tz)
                .header("application_id", params.application_id)
                .header("auth-type", "cognito")
                .header("authorization", format!("Bearer {}", current_token))
                .header("content-type", "application/json")
                .header("accept", "*/*")
                .send()
                .await
            {
                Ok(response) => response,
                Err(error) => {
                    log_crm_source_exchange(
                        "GET",
                        endpoint,
                        None,
                        request_started,
                        Some(serde_json::json!({"query": query})),
                        None,
                        None,
                        "transport_error_after_auth_retry",
                        Some(error.to_string()),
                    )
                    .await;
                    return Err(error)
                        .with_context(|| format!("Retry HTTP request to {} failed", endpoint));
                }
            };
        }
    }
    let status = resp.status();
    let headers = format_redacted_headers(resp.headers());
    let body = resp
        .text()
        .await
        .with_context(|| format!("Failed to read response body from {}", endpoint))?;
    let response_payload = serde_json::from_str::<Value>(&body).ok();
    log_crm_source_exchange(
        "GET",
        endpoint,
        Some(status.as_u16()),
        request_started,
        Some(serde_json::json!({"query": query})),
        response_payload,
        Some(body.len()),
        if status.is_success() {
            "success"
        } else {
            "http_error"
        },
        (!status.is_success()).then(|| format!("HTTP {}", status)),
    )
    .await;

    debug!(
        "Response from {} [{} to {}] — status: {}, elapsed_ms: {}, headers: {}, body_bytes: {}",
        endpoint,
        from_date,
        to_date,
        status,
        request_started.elapsed().as_millis(),
        headers,
        body.len()
    );

    if !status.is_success() {
        // Log only a bounded UTF-8-safe preview, retaining the original body length.
        const MAX_ERROR_BODY_LOG_BYTES: usize = 4096;
        let preview_end = body
            .char_indices()
            .map(|(index, ch)| index + ch.len_utf8())
            .take_while(|end| *end <= MAX_ERROR_BODY_LOG_BYTES)
            .last()
            .unwrap_or(0);
        let body_preview = &body[..preview_end];
        debug!(
            "Error response preview from {} [{} to {}] (HTTP {}): body_bytes={}, preview_bytes={}, body_preview={:?}",
            endpoint, from_date, to_date, status, body.len(), body_preview.len(), body_preview
        );
        let err = sanitized_response_error(endpoint, status, &body);
        if is_signed_url_generation_failure(&err) {
            info!("{}", err);
        } else {
            error!("{}", err);
        }
        return Err(err);
    }

    trace!("Parsing JSON response from {}...", endpoint);
    let parsed: Value =
        serde_json::from_str(&body).with_context(|| format!("Invalid JSON from {}", endpoint))?;
    trace!("Successfully parsed JSON from {}.", endpoint);
    Ok(parsed)
}

fn sanitized_response_error(
    endpoint: &str,
    status: reqwest::StatusCode,
    body: &str,
) -> anyhow::Error {
    if is_signed_url_generation_failure(&anyhow::anyhow!("{}", body)) {
        anyhow::anyhow!(
            "{} returned HTTP {}: failed to generate signed url",
            endpoint,
            status
        )
    } else {
        anyhow::anyhow!("{} returned HTTP {}", endpoint, status)
    }
}

fn is_signed_url_generation_failure(err: &anyhow::Error) -> bool {
    err.to_string()
        .to_ascii_lowercase()
        .contains("failed to generate signed url")
}

type DateRange = (String, String);

fn split_range_in_half(from: &str, to: &str) -> Result<Option<(DateRange, DateRange)>> {
    let start =
        Date::strptime("%Y-%m-%d", from).with_context(|| format!("Invalid from_date: {}", from))?;
    let end = Date::strptime("%Y-%m-%d", to).with_context(|| format!("Invalid to_date: {}", to))?;

    if start > end {
        anyhow::bail!("from_date ({}) is after to_date ({})", from, to);
    }

    if start == end {
        return Ok(None);
    }

    let days = start.until(end)?.get_days();
    let left_end = start.checked_add((days / 2).days())?;
    let right_start = left_end.checked_add(1.day())?;

    Ok(Some((
        (start.to_string(), left_end.to_string()),
        (right_start.to_string(), end.to_string()),
    )))
}

// ──────────────────────────────────────────────────────────────
// Monthly date splitting
// ──────────────────────────────────────────────────────────────

/// Split an inclusive date range into consecutive windows of at most max_days.
fn split_by_days(from: &str, to: &str, max_days: u32) -> Result<Vec<(String, String)>> {
    let start =
        Date::strptime("%Y-%m-%d", from).with_context(|| format!("Invalid from_date: {}", from))?;
    let end = Date::strptime("%Y-%m-%d", to).with_context(|| format!("Invalid to_date: {}", to))?;

    if start > end {
        anyhow::bail!("from_date ({}) is after to_date ({})", from, to);
    }
    if max_days == 0 {
        return Ok(vec![(from.to_string(), to.to_string())]);
    }

    let mut ranges = Vec::new();
    let mut cursor = start;
    while cursor <= end {
        let candidate_end = cursor.checked_add((i64::from(max_days) - 1).days())?;
        let batch_end = candidate_end.min(end);
        ranges.push((cursor.to_string(), batch_end.to_string()));
        cursor = batch_end.checked_add(1.day())?;
    }
    Ok(ranges)
}

#[cfg(test)]
mod report_range_limit_tests {
    use super::*;

    #[test]
    fn splits_into_configured_inclusive_windows_without_gaps() {
        assert_eq!(
            split_by_days("2026-01-01", "2026-02-05", 30).unwrap(),
            vec![
                ("2026-01-01".to_string(), "2026-01-30".to_string()),
                ("2026-01-31".to_string(), "2026-02-05".to_string()),
            ]
        );
    }

    #[test]
    fn supports_custom_limits_and_leap_days() {
        assert_eq!(
            split_by_days("2024-02-27", "2024-03-02", 3).unwrap(),
            vec![
                ("2024-02-27".to_string(), "2024-02-29".to_string()),
                ("2024-03-01".to_string(), "2024-03-02".to_string()),
            ]
        );
    }

    #[test]
    fn zero_keeps_the_full_server_managed_range() {
        assert_eq!(
            split_by_days("2026-01-01", "2026-03-15", 0).unwrap(),
            vec![("2026-01-01".to_string(), "2026-03-15".to_string())]
        );
    }

    #[test]
    fn rejects_reversed_date_ranges() {
        assert!(split_by_days("2026-02-01", "2026-01-01", 30).is_err());
    }
}

/// Split [from, to] into monthly slices.
/// E.g. 2026-01-01 to 2026-03-15 → [(01-01, 01-31), (02-01, 02-28), (03-01, 03-15)]
pub fn split_monthly(from: &str, to: &str) -> Result<Vec<(String, String)>> {
    let start =
        Date::strptime("%Y-%m-%d", from).with_context(|| format!("Invalid from_date: {}", from))?;
    let end = Date::strptime("%Y-%m-%d", to).with_context(|| format!("Invalid to_date: {}", to))?;

    if start > end {
        anyhow::bail!("from_date ({}) is after to_date ({})", from, to);
    }

    let mut batches = Vec::new();
    let mut cursor = start;

    while cursor <= end {
        // End of current month
        let month_end = last_day_of_month(cursor.year(), cursor.month())
            .context("Failed to calculate the last day of the month")?;

        let batch_end = if month_end > end { end } else { month_end };
        batches.push((cursor.to_string(), batch_end.to_string()));

        // Move to 1st of next month
        if cursor.month() == 12 {
            cursor = Date::new(cursor.year() + 1, 1, 1).unwrap_or(end);
        } else {
            cursor = Date::new(cursor.year(), cursor.month() + 1, 1).unwrap_or(end);
        }
    }

    Ok(batches)
}

/// Return the last day of the given month.
fn last_day_of_month(year: i16, month: i8) -> Option<Date> {
    let (y, m) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    Date::new(y, m, 1).ok()?.checked_sub(1.day()).ok()
}

/// Extract download URLs from report results.
pub fn extract_urls(results: &Value) -> Vec<(String, String)> {
    let mut urls = Vec::new();

    if let Value::Object(map) = results {
        for (key, val) in map {
            extract_urls_for_key(key, val, &mut urls);
        }
    }
    urls
}

fn extract_urls_for_key(key: &str, val: &Value, urls: &mut Vec<(String, String)>) {
    let mut stack = vec![val];
    while let Some(current) = stack.pop() {
        if let Some(url) = extract_data_url(current) {
            urls.push((key.to_string(), url));
            continue;
        }

        if let Value::Array(arr) = current {
            for item in arr.iter().rev() {
                if item.is_object() || item.is_array() {
                    stack.push(item);
                }
            }
        }
    }
}

fn extract_data_url(val: &Value) -> Option<String> {
    val.get("data")
        .and_then(|d| d.get("url"))
        .and_then(|u| u.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

// ──────────────────────────────────────────────────────────────
// Redacted Headers
// ──────────────────────────────────────────────────────────────

fn format_redacted_headers(headers: &reqwest::header::HeaderMap) -> String {
    let mut s = String::new();
    s.push('{');
    let mut first = true;
    for (name, value) in headers.iter() {
        if !first {
            s.push_str(", ");
        }
        first = false;

        let name_str = name.as_str();
        s.push('"');
        s.push_str(name_str);
        s.push_str("\": ");

        match name_str.to_ascii_lowercase().as_str() {
            "authorization" | "set-cookie" | "cookie" => {
                s.push_str("\"<REDACTED>\"");
            }
            _ => {
                // Safely convert header value to a string, or format it as opaque bytes
                if let Ok(v) = value.to_str() {
                    s.push('"');
                    s.push_str(v);
                    s.push('"');
                } else {
                    write!(&mut s, "{:?}", value.as_bytes()).unwrap_or_default();
                }
            }
        }
    }
    s.push('}');
    s
}

// ──────────────────────────────────────────────────────────────
// Tests
// ──────────────────────────────────────────────────────────────

async fn cleanup_old_reports(download_dir: &Path, retention_days: u64) {
    if retention_days == 0 {
        return;
    }

    let threshold =
        SystemTime::now() - std::time::Duration::from_secs(retention_days * 24 * 60 * 60);
    let prefixes = ["ticket_report_", "call_logs_", "lead_report_", "users_"];

    if let Ok(mut entries) = fs::read_dir(download_dir).await {
        while let Ok(Some(entry)) = entries.next_entry().await {
            if let Ok(metadata) = entry.metadata().await {
                if metadata.is_file() {
                    if let Some(name) = entry.file_name().to_str() {
                        if name.ends_with(".csv") && prefixes.iter().any(|&p| name.starts_with(p)) {
                            if let Ok(modified) = metadata.modified() {
                                if modified < threshold {
                                    if let Err(e) = fs::remove_file(entry.path()).await {
                                        error!(
                                            "Failed to delete old CRM report '{}': {:#}",
                                            name, e
                                        );
                                    } else {
                                        info!("Deleted old CRM report: {}", name);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct ReportCompletionMarker {
    files: Vec<String>,
}

fn completion_marker_path(
    download_dir: &Path,
    report_key: &str,
    from: &str,
    to: &str,
) -> std::path::PathBuf {
    let safe = |value: &str| {
        value
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect::<String>()
    };
    download_dir.join(format!(
        ".crm_complete_{}_{}_{}.json",
        safe(report_key),
        safe(from),
        safe(to)
    ))
}

async fn has_recent_completion_marker(
    download_dir: &Path,
    report_key: &str,
    from: &str,
    to: &str,
    window_seconds: u64,
) -> bool {
    let marker_path = completion_marker_path(download_dir, report_key, from, to);
    let Ok(metadata) = tokio::fs::metadata(&marker_path).await else {
        return false;
    };
    let threshold = SystemTime::now() - std::time::Duration::from_secs(window_seconds);
    if metadata
        .modified()
        .map_or(true, |modified| modified < threshold)
    {
        return false;
    }
    let Ok(contents) = tokio::fs::read(&marker_path).await else {
        return false;
    };
    let Ok(marker) = serde_json::from_slice::<ReportCompletionMarker>(&contents) else {
        return false;
    };
    if marker.files.is_empty() {
        return false;
    }
    marker
        .files
        .iter()
        .all(|filename| download_dir.join(filename).is_file())
}

async fn write_completion_marker(
    download_dir: &Path,
    report_key: &str,
    from: &str,
    to: &str,
    files: &[String],
) -> Result<()> {
    let marker_path = completion_marker_path(download_dir, report_key, from, to);
    let contents = serde_json::to_vec(&ReportCompletionMarker {
        files: files.to_vec(),
    })?;
    tokio::fs::write(&marker_path, contents)
        .await
        .with_context(|| {
            format!(
                "Failed to write report completion marker for {}",
                report_key
            )
        })?;
    Ok(())
}

async fn snapshot_report_files(download_dir: &Path) -> HashSet<String> {
    let mut files = HashSet::new();
    let Ok(mut entries) = fs::read_dir(download_dir).await else {
        return files;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        if !entry
            .file_type()
            .await
            .map(|kind| kind.is_file())
            .unwrap_or(false)
        {
            continue;
        }
        if let Some(name) = entry.file_name().to_str() {
            if ["ticket_report_", "call_logs_", "lead_report_", "users_"]
                .iter()
                .any(|prefix| name.starts_with(prefix))
                && name.ends_with(".csv")
            {
                files.insert(name.to_string());
            }
        }
    }
    files
}

async fn has_recent_download(download_dir: &Path, prefix: &str, window_seconds: u64) -> bool {
    if window_seconds == 0 {
        return false;
    }

    let threshold = SystemTime::now() - std::time::Duration::from_secs(window_seconds);

    if let Ok(mut entries) = fs::read_dir(download_dir).await {
        while let Ok(Some(entry)) = entries.next_entry().await {
            if let Ok(metadata) = entry.metadata().await {
                if metadata.is_file() {
                    if let Some(name) = entry.file_name().to_str() {
                        if name.starts_with(prefix)
                            && name.ends_with(".csv")
                            && !name.contains("_gui_")
                        {
                            if let Ok(modified) = metadata.modified() {
                                if modified >= threshold {
                                    return true;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[tokio::test]
    async fn test_completion_marker_requires_all_report_files_to_exist() {
        let dir = tempdir().unwrap();
        let first = "ticket_report_part_a.csv".to_string();
        let second = "ticket_report_part_b.csv".to_string();
        std::fs::write(dir.path().join(&first), "a").unwrap();
        std::fs::write(dir.path().join(&second), "b").unwrap();
        write_completion_marker(
            dir.path(),
            "tickets",
            "2026-01-01",
            "2026-10-18",
            &[first.clone(), second.clone()],
        )
        .await
        .unwrap();
        assert!(
            has_recent_completion_marker(dir.path(), "tickets", "2026-01-01", "2026-10-18", 60)
                .await
        );
        std::fs::remove_file(dir.path().join(second)).unwrap();
        assert!(
            !has_recent_completion_marker(dir.path(), "tickets", "2026-01-01", "2026-10-18", 60)
                .await
        );
    }

    #[tokio::test]
    async fn test_has_recent_download() {
        let dir = tempdir().unwrap();
        let path = dir.path();
        let file_path = path.join("ticket_report_123.csv");
        std::fs::write(&file_path, "dummy").unwrap();

        // With window > 0, should find the recent file
        assert!(has_recent_download(path, "ticket_report_", 30).await);

        // With window = 0, should always return false
        assert!(!has_recent_download(path, "ticket_report_", 0).await);

        // GUI exports must not suppress a legacy-mode users download.
        let gui_users = path.join("users_gui_all_20261208.csv");
        std::fs::write(&gui_users, "gui").unwrap();
        assert!(!has_recent_download(path, "users_", 30).await);

        // Different prefix should not match
        assert!(!has_recent_download(path, "call_logs_", 30).await);

        // Ensure older files are ignored, we change the modified time of the file to 1 hour ago
        let one_hour_ago = SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::set_times(
            &file_path,
            std::fs::FileTimes::new().set_modified(one_hour_ago),
        )
        .unwrap();
        assert!(!has_recent_download(path, "ticket_report_", 30).await);
    }

    #[tokio::test]
    async fn test_cleanup_old_reports() {
        let dir = tempdir().unwrap();
        let path = dir.path();

        // 4 prefixes: ticket_report_, call_logs_, lead_report_, users_
        let old_ticket = path.join("ticket_report_old.csv");
        let old_lead = path.join("lead_report_old.csv");
        let old_call = path.join("call_logs_old.csv");
        let old_users = path.join("users_old.csv");

        let recent_ticket = path.join("ticket_report_new.csv");
        let recent_lead = path.join("lead_report_new.csv");
        let recent_call = path.join("call_logs_new.csv");
        let recent_users = path.join("users_new.csv");

        let other_csv = path.join("other_data.csv");
        let other_txt = path.join("ticket_report_123.txt");

        std::fs::write(&old_ticket, "dummy").unwrap();
        std::fs::write(&old_lead, "dummy").unwrap();
        std::fs::write(&old_call, "dummy").unwrap();
        std::fs::write(&old_users, "dummy").unwrap();

        std::fs::write(&recent_ticket, "dummy").unwrap();
        std::fs::write(&recent_lead, "dummy").unwrap();
        std::fs::write(&recent_call, "dummy").unwrap();
        std::fs::write(&recent_users, "dummy").unwrap();

        std::fs::write(&other_csv, "dummy").unwrap();
        std::fs::write(&other_txt, "dummy").unwrap();

        let old_time = SystemTime::now() - std::time::Duration::from_secs(3 * 24 * 60 * 60); // 3 days ago
        for file in [
            &old_ticket,
            &old_lead,
            &old_call,
            &old_users,
            &other_csv,
            &other_txt,
        ] {
            std::fs::set_times(file, std::fs::FileTimes::new().set_modified(old_time)).unwrap();
        }

        // Run cleanup with retention 0 (should do nothing)
        cleanup_old_reports(path, 0).await;
        assert!(old_ticket.exists());
        assert!(old_lead.exists());
        assert!(old_call.exists());
        assert!(old_users.exists());

        // Run cleanup with retention 2 days (deletes files older than 2 days)
        cleanup_old_reports(path, 2).await;

        // Old reports of all 4 prefixes should be deleted
        assert!(!old_ticket.exists());
        assert!(!old_lead.exists());
        assert!(!old_call.exists());
        assert!(!old_users.exists());

        // Recent reports and unrelated files should be kept
        assert!(recent_ticket.exists());
        assert!(recent_lead.exists());
        assert!(recent_call.exists());
        assert!(recent_users.exists());
        assert!(other_csv.exists());
        assert!(other_txt.exists());
    }

    #[test]
    fn test_split_monthly_single_month() {
        let batches = split_monthly("2026-01-05", "2026-01-20").unwrap();
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0], ("2026-01-05".into(), "2026-01-20".into()));
    }

    #[test]
    fn test_split_monthly_multi() {
        let batches = split_monthly("2026-01-01", "2026-03-15").unwrap();
        assert_eq!(batches.len(), 3);
        assert_eq!(batches[0], ("2026-01-01".into(), "2026-01-31".into()));
        assert_eq!(batches[1], ("2026-02-01".into(), "2026-02-28".into()));
        assert_eq!(batches[2], ("2026-03-01".into(), "2026-03-15".into()));
    }

    #[test]
    fn test_split_monthly_leap_year() {
        let batches = split_monthly("2024-02-01", "2024-02-29").unwrap();
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0], ("2024-02-01".into(), "2024-02-29".into()));
    }

    #[test]
    fn test_last_day_feb() {
        assert_eq!(
            last_day_of_month(2024, 2),
            Some(Date::new(2024, 2, 29).unwrap())
        );
        assert_eq!(
            last_day_of_month(2025, 2),
            Some(Date::new(2025, 2, 28).unwrap())
        );
    }

    #[test]
    fn test_split_range_in_half_even_days() {
        let split = split_range_in_half("2026-01-01", "2026-01-04")
            .unwrap()
            .unwrap();
        assert_eq!(split.0, ("2026-01-01".into(), "2026-01-02".into()));
        assert_eq!(split.1, ("2026-01-03".into(), "2026-01-04".into()));
    }

    #[test]
    fn test_split_range_in_half_odd_days() {
        let split = split_range_in_half("2026-01-01", "2026-01-05")
            .unwrap()
            .unwrap();
        assert_eq!(split.0, ("2026-01-01".into(), "2026-01-03".into()));
        assert_eq!(split.1, ("2026-01-04".into(), "2026-01-05".into()));
    }

    #[test]
    fn test_split_range_in_half_single_day() {
        let split = split_range_in_half("2026-01-01", "2026-01-01").unwrap();
        assert!(split.is_none());
    }

    #[test]
    fn test_recursive_range_splitting_preserves_exact_inclusive_coverage() {
        use jiff::civil::Date;
        fn collect_ranges(from: &str, to: &str, out: &mut Vec<(String, String)>) {
            match split_range_in_half(from, to).unwrap() {
                Some((left, right)) => {
                    collect_ranges(&left.0, &left.1, out);
                    collect_ranges(&right.0, &right.1, out);
                }
                None => out.push((from.to_string(), to.to_string())),
            }
        }
        for (from, to) in [
            ("2026-01-01", "2026-01-04"),
            ("2026-01-01", "2026-01-05"),
            ("2024-02-26", "2024-03-02"),
            ("2026-08-08", "2026-10-18"),
        ] {
            let start = Date::strptime("%Y-%m-%d", from).unwrap();
            let end = Date::strptime("%Y-%m-%d", to).unwrap();
            let mut ranges = Vec::new();
            collect_ranges(from, to, &mut ranges);
            let mut actual_dates = Vec::new();
            for (range_start, range_end) in &ranges {
                let range_start = Date::strptime("%Y-%m-%d", range_start).unwrap();
                let range_end = Date::strptime("%Y-%m-%d", range_end).unwrap();
                assert!(range_start <= range_end, "split produced an inverted range");
                let mut date = range_start;
                while date <= range_end {
                    actual_dates.push(date);
                    date = date.checked_add(1.day()).expect("date range remains valid");
                }
            }
            let mut expected_dates = Vec::new();
            let mut date = start;
            while date <= end {
                expected_dates.push(date);
                date = date.checked_add(1.day()).expect("date range remains valid");
            }
            assert_eq!(
                actual_dates, expected_dates,
                "coverage mismatch for {from}..{to}"
            );
        }
    }

    #[test]
    fn test_extract_urls_from_any_report_array() {
        let results = serde_json::json!({
            "tickets": [
                {"data": {"url": "https://example.com/tickets-1.csv"}},
                {"data": {"url": "https://example.com/tickets-2.csv"}}
            ],
            "leads": {"data": {"url": "https://example.com/leads.csv"}}
        });

        let urls = extract_urls(&results);
        assert_eq!(
            urls,
            vec![
                ("leads".into(), "https://example.com/leads.csv".into()),
                ("tickets".into(), "https://example.com/tickets-1.csv".into()),
                ("tickets".into(), "https://example.com/tickets-2.csv".into()),
            ]
        );
    }

    #[test]
    fn test_format_redacted_headers() {
        use reqwest::header::{HeaderMap, HeaderName, HeaderValue};

        let mut headers = HeaderMap::new();
        headers.insert(
            HeaderName::from_static("authorization"),
            HeaderValue::from_static("Bearer super_secret_token"),
        );
        headers.insert(
            HeaderName::from_static("set-cookie"),
            HeaderValue::from_static("session_id=12345; Secure; HttpOnly"),
        );
        headers.insert(
            HeaderName::from_static("content-type"),
            HeaderValue::from_static("application/json"),
        );
        headers.insert(
            HeaderName::from_static("x-api-version"),
            HeaderValue::from_static("v1"),
        );

        let redacted = format_redacted_headers(&headers);

        // Sensitive headers should be redacted
        assert!(redacted.contains("\"authorization\": \"<REDACTED>\""));
        assert!(redacted.contains("\"set-cookie\": \"<REDACTED>\""));

        // Non-sensitive headers should be present and unredacted
        assert!(redacted.contains("\"content-type\": \"application/json\""));
        assert!(redacted.contains("\"x-api-version\": \"v1\""));

        // Verify the sensitive values are NOT present anywhere in the string
        assert!(!redacted.contains("super_secret_token"));
        assert!(!redacted.contains("session_id=12345"));
    }
}

#[tokio::test]
async fn test_users_base64_processing_failure_is_propagated() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let value = serde_json::json!({"base64_data": "not-valid-base64"});

    let result = process_users_base64_payload(&value, "users", dir.path(), true).await;

    assert!(result.is_err());
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("Failed to process users Base64 payload"));
}

#[tokio::test]
async fn test_fetch_error_waits_for_download_processor_to_finish() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::sync::oneshot;

    let processor_finished = Arc::new(AtomicBool::new(false));
    let finished = Arc::clone(&processor_finished);
    let (release_tx, release_rx) = oneshot::channel();
    let processor = tokio::spawn(async move {
        release_rx.await.expect("test releases download processor");
        finished.store(true, Ordering::SeqCst);
        Ok(())
    });

    let finish_task = tokio::spawn(finish_fetch_and_downloads::<()>(
        Err(anyhow::anyhow!("report fetch failed")),
        processor,
    ));
    tokio::task::yield_now().await;

    assert!(
        !finish_task.is_finished(),
        "fetch error must wait for processor"
    );
    release_tx
        .send(())
        .expect("download processor is still waiting");

    let result = finish_task.await.expect("finish task should not panic");
    assert!(result.is_err());
    assert!(processor_finished.load(Ordering::SeqCst));
    assert_eq!(result.unwrap_err().to_string(), "report fetch failed");
}

#[test]
fn test_sanitized_response_error_omits_body() {
    let err = sanitized_response_error(
        "sample-endpoint",
        reqwest::StatusCode::INTERNAL_SERVER_ERROR,
        "sample response data",
    );
    assert_eq!(
        err.to_string(),
        "sample-endpoint returned HTTP 500 Internal Server Error"
    );
}

#[test]
fn test_sanitized_response_error_keeps_signed_url_marker() {
    let err = sanitized_response_error(
        "sample-endpoint",
        reqwest::StatusCode::INTERNAL_SERVER_ERROR,
        "Failed to generate signed URL",
    );
    assert!(is_signed_url_generation_failure(&err));
    assert!(!err.to_string().contains("response data"));
}

#[test]
fn test_is_signed_url_generation_failure() {
    let err = anyhow::anyhow!("500 Internal Server Error: Failed to generate signed url");
    assert!(is_signed_url_generation_failure(&err));

    let err2 = anyhow::anyhow!("Some other error");
    assert!(!is_signed_url_generation_failure(&err2));
}
