use crate::wxcc::{auth, config::WxccConfig};
use anyhow::{bail, Context, Result};
use jiff::Timestamp;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::Path,
};

const PAGE_SIZE: usize = 100;
const MAX_PAGES: usize = 10_000;
const MAX_RATE_LIMIT_RETRIES: usize = 5;

#[derive(Debug, Clone)]
pub struct WxccHttpError {
    pub status: u16,
    pub tracking_id: Option<String>,
}

impl std::fmt::Display for WxccHttpError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "Cisco WxCC API rejected the request (HTTP {})",
            self.status
        )
    }
}

impl std::error::Error for WxccHttpError {}

fn response_tracking_id(headers: &reqwest::header::HeaderMap) -> Option<String> {
    ["tracking-id", "x-request-id", "x-correlation-id"]
        .iter()
        .find_map(|name| headers.get(*name).and_then(|value| value.to_str().ok()))
        .map(str::trim)
        .filter(|value| {
            !value.is_empty()
                && value.len() <= 128
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"-_.:".contains(&byte))
        })
        .map(str::to_string)
}

// Keep the exchange fields explicit so request and response diagnostics remain auditable.
#[allow(clippy::too_many_arguments)]
async fn log_webex_http_exchange(
    method: &str,
    endpoint: &str,
    status: Option<u16>,
    started: std::time::Instant,
    request_body: Option<Value>,
    response_body: Option<Value>,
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
        "outcome": outcome,
        "error": error
    });
    let _ = tokio::task::spawn_blocking(move || {
        crm_tool::http_diagnostics::write_http_exchange_log("wxcc_handler", event)
    })
    .await
    .map_err(|error| tracing::error!(%error, "Webex API diagnostics task failed"))
    .and_then(|result| {
        result.map_err(|error| tracing::error!(%error, "Webex API diagnostics write failed"))
    });
}

fn rate_limit_retry_delay(retry_after: Option<&str>, retry_index: usize) -> std::time::Duration {
    if let Some(value) = retry_after {
        if let Ok(seconds) = value.trim().parse::<u64>() {
            return std::time::Duration::from_secs(seconds);
        }
        let normalized = value.trim().replace(" GMT", " +0000");
        if let Ok(retry_at) = Timestamp::strptime("%a, %d %b %Y %T %z", &normalized) {
            let seconds = retry_at
                .as_second()
                .saturating_sub(Timestamp::now().as_second())
                .max(0) as u64;
            return std::time::Duration::from_secs(seconds);
        }
    }
    std::time::Duration::from_secs(1_u64 << retry_index.min(4))
}

#[derive(Clone)]
struct ApiClient {
    client: reqwest::Client,
    base_url: String,
    org_id: String,
    access_token: String,
}

impl ApiClient {
    fn new(config: &WxccConfig) -> Result<Self> {
        let base_url = config.api_base_url.trim().trim_end_matches('/');
        let host = base_url
            .strip_prefix("https://")
            .and_then(|value| value.split('/').next())
            .unwrap_or_default();
        if !host.ends_with(".cisco.com") || host.contains('@') {
            bail!("api_base_url must use the official HTTPS Cisco Contact Center API host for your region");
        }
        if config.org_id.trim().is_empty() {
            bail!("org_id must be configured before data collection");
        }
        let access_token = config
            .access_token
            .as_deref()
            .filter(|token| !token.is_empty())
            .context("No Webex access token is stored; run auth authorize-url first")?
            .to_string();
        Ok(Self {
            client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(60))
                .build()
                .context("Failed to create Webex Contact Center HTTP client")?,
            base_url: base_url.to_string(),
            org_id: config.org_id.trim().to_string(),
            access_token,
        })
    }

    fn endpoint(&self, path: &str) -> Result<String> {
        let path = path.trim_start_matches('/');
        let is_v2 = path.starts_with("v2/");
        let is_resource_get = [
            "skill-profile/",
            "agent-profile/",
            "multimedia-profile/",
            "user/",
        ]
        .iter()
        .any(|prefix| {
            path.strip_prefix(prefix).is_some_and(|id| {
                !id.is_empty() && !id.contains('/') && !id.chars().any(char::is_control)
            })
        });
        if !is_v2 && !is_resource_get {
            bail!("Only documented Webex Contact Center v2 list and supported resource detail paths are allowed (got {path})");
        }
        Ok(format!(
            "{}/organization/{}/{}",
            self.base_url,
            urlencoding::encode(&self.org_id),
            path
        ))
    }

    // This wrapper mirrors the HTTP exchange fields passed to the shared diagnostics writer.
    #[allow(clippy::too_many_arguments)]
    async fn log_exchange(
        &self,
        method: &str,
        path: &str,
        status: Option<u16>,
        started: std::time::Instant,
        request_body: Option<Value>,
        response_body: Option<Value>,
        outcome: &str,
        error: Option<String>,
    ) {
        let event = serde_json::json!({
            "event": "http_exchange",
            "method": method,
            "endpoint": path,
            "status": status,
            "duration_ms": started.elapsed().as_millis(),
            "request_body": request_body,
            "response_body": response_body,
            "outcome": outcome,
            "error": error
        });
        let _ = tokio::task::spawn_blocking(move || {
            crm_tool::http_diagnostics::write_http_exchange_log("wxcc_handler", event)
        })
        .await
        .map_err(|error| tracing::error!(%error, "WxCC API diagnostics task failed"))
        .and_then(|result| {
            result.map_err(|error| tracing::error!(%error, "WxCC API diagnostics write failed"))
        });
    }

    async fn get_optional(&self, path: &str) -> Result<Option<Value>> {
        let mut retries = 0usize;
        loop {
            let url = self.endpoint(path)?;
            let started = std::time::Instant::now();
            let response = match self
                .client
                .get(&url)
                .bearer_auth(&self.access_token)
                .header(reqwest::header::ACCEPT, "application/json")
                .send()
                .await
            {
                Ok(response) => response,
                Err(error) => {
                    self.log_exchange(
                        "GET",
                        path,
                        None,
                        started,
                        None,
                        None,
                        "transport_error",
                        Some(error.to_string()),
                    )
                    .await;
                    return Err(error)
                        .with_context(|| format!("Request failed for Webex API resource {path}"));
                }
            };
            let status = response.status();
            let tracking_id = response_tracking_id(response.headers());
            let retry_after = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
            let body = match response.text().await {
                Ok(body) => body,
                Err(error) => {
                    self.log_exchange(
                        "GET",
                        path,
                        Some(status.as_u16()),
                        started,
                        None,
                        None,
                        "response_read_error",
                        Some(error.to_string()),
                    )
                    .await;
                    return Err(error)
                        .with_context(|| format!("Failed to read Webex API resource {path}"));
                }
            };
            let response_value = serde_json::from_str::<Value>(&body).ok();
            self.log_exchange(
                "GET",
                path,
                Some(status.as_u16()),
                started,
                None,
                response_value.clone(),
                if status.is_success() {
                    "success"
                } else if status.as_u16() == 429 {
                    "rate_limited"
                } else {
                    "http_error"
                },
                (!status.is_success()).then(|| format!("HTTP {}", status)),
            )
            .await;

            if status.as_u16() == 404 {
                return Ok(None);
            }
            if status.as_u16() == 429 && retries < MAX_RATE_LIMIT_RETRIES {
                let delay = rate_limit_retry_delay(retry_after.as_deref(), retries);
                tracing::warn!(
                    resource = path,
                    retry = retries + 1,
                    max_retries = MAX_RATE_LIMIT_RETRIES,
                    delay_seconds = delay.as_secs(),
                    "Webex API rate limit reached; retrying detail request"
                );
                tokio::time::sleep(delay).await;
                retries += 1;
                continue;
            }
            if !status.is_success() {
                return Err(WxccHttpError {
                    status: status.as_u16(),
                    tracking_id,
                }
                .into());
            }
            let value =
                response_value.context(format!("Webex API returned invalid JSON for {path}"))?;
            return Ok(Some(response_resource(value)));
        }
    }

    async fn get(&self, path: &str) -> Result<Value> {
        match self.get_optional(path).await? {
            Some(value) => Ok(value),
            None => Err(WxccHttpError {
                status: 404,
                tracking_id: None,
            }
            .into()),
        }
    }

    async fn put(&self, path: &str, body: &Value) -> Result<Value> {
        let mut retries = 0usize;
        loop {
            let url = self.endpoint(path)?;
            let started = std::time::Instant::now();
            let response = match self
                .client
                .put(&url)
                .bearer_auth(&self.access_token)
                .header(reqwest::header::ACCEPT, "application/json")
                .json(body)
                .send()
                .await
            {
                Ok(response) => response,
                Err(error) => {
                    self.log_exchange(
                        "PUT",
                        path,
                        None,
                        started,
                        Some(body.clone()),
                        None,
                        "transport_error",
                        Some(error.to_string()),
                    )
                    .await;
                    return Err(error).context(format!(
                        "outcome_unknown: Webex update request failed for {path}"
                    ));
                }
            };
            let status = response.status();
            let retry_after = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
            let response_body = match response.text().await {
                Ok(body) => body,
                Err(error) => {
                    self.log_exchange(
                        "PUT",
                        path,
                        Some(status.as_u16()),
                        started,
                        Some(body.clone()),
                        None,
                        "response_read_error",
                        Some(error.to_string()),
                    )
                    .await;
                    return Err(error).with_context(|| {
                        format!("Webex update response could not be read for {path}")
                    });
                }
            };
            let response_value = serde_json::from_str::<Value>(&response_body).ok();
            self.log_exchange(
                "PUT",
                path,
                Some(status.as_u16()),
                started,
                Some(body.clone()),
                response_value.clone(),
                if status.is_success() {
                    "success"
                } else if status.as_u16() == 429 {
                    "rate_limited"
                } else {
                    "http_error"
                },
                (!status.is_success()).then(|| format!("HTTP {}", status)),
            )
            .await;
            if status.as_u16() == 429 && retries < MAX_RATE_LIMIT_RETRIES {
                let delay = rate_limit_retry_delay(retry_after.as_deref(), retries);
                tokio::time::sleep(delay).await;
                retries += 1;
                continue;
            }
            if !status.is_success() {
                bail!("Webex API rejected update for {path} (HTTP {})", status);
            }
            let value = response_value
                .context(format!("Webex API returned invalid update JSON for {path}"))?;
            return Ok(response_resource(value));
        }
    }

    async fn list_page(
        &self,
        path: &str,
        page: usize,
    ) -> Result<(Vec<Value>, Option<usize>, Option<usize>)> {
        let mut retries = 0usize;
        loop {
            let url = self.endpoint(path)?;
            let started = std::time::Instant::now();
            let response = match self
                .client
                .get(&url)
                .query(&[("page", page), ("pageSize", PAGE_SIZE)])
                .bearer_auth(&self.access_token)
                .header(reqwest::header::ACCEPT, "application/json")
                .send()
                .await
            {
                Ok(response) => response,
                Err(error) => {
                    self.log_exchange(
                        "GET",
                        path,
                        None,
                        started,
                        Some(serde_json::json!({"page": page, "pageSize": PAGE_SIZE})),
                        None,
                        "transport_error",
                        Some(error.to_string()),
                    )
                    .await;
                    return Err(error).with_context(|| {
                        format!("Request failed while listing {path}, page {page}")
                    });
                }
            };
            let status = response.status();
            let retry_after = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
            let body = match response.text().await {
                Ok(body) => body,
                Err(error) => {
                    self.log_exchange(
                        "GET",
                        path,
                        Some(status.as_u16()),
                        started,
                        Some(serde_json::json!({"page": page, "pageSize": PAGE_SIZE})),
                        None,
                        "response_read_error",
                        Some(error.to_string()),
                    )
                    .await;
                    return Err(error).with_context(|| {
                        format!("Failed to read Webex list response for {path}, page {page}")
                    });
                }
            };
            let response_value = serde_json::from_str::<Value>(&body).ok();
            self.log_exchange(
                "GET",
                path,
                Some(status.as_u16()),
                started,
                Some(serde_json::json!({"page": page, "pageSize": PAGE_SIZE})),
                response_value.clone(),
                if status.is_success() {
                    "success"
                } else if status.as_u16() == 429 {
                    "rate_limited"
                } else {
                    "http_error"
                },
                (!status.is_success()).then(|| format!("HTTP {}", status)),
            )
            .await;

            if status.as_u16() == 429 && retries < MAX_RATE_LIMIT_RETRIES {
                let delay = rate_limit_retry_delay(retry_after.as_deref(), retries);
                tracing::warn!(
                    resource = path,
                    page,
                    retry = retries + 1,
                    max_retries = MAX_RATE_LIMIT_RETRIES,
                    delay_seconds = delay.as_secs(),
                    "Webex API rate limit reached; retrying list request"
                );
                tokio::time::sleep(delay).await;
                retries += 1;
                continue;
            }
            if !status.is_success() {
                bail!("Webex API rejected {path}, page {page} (HTTP {})", status);
            }
            let value = response_value.context(format!(
                "Webex API returned invalid JSON for {path}, page {page}"
            ))?;
            let total_pages = response_total_pages(&value);
            let total_records = response_total_records(&value);
            let items = response_items(value).with_context(|| {
                format!("Unexpected list response shape for {path}, page {page}")
            })?;
            return Ok((items, total_pages, total_records));
        }
    }

    async fn list(&self, path: &str) -> Result<Vec<Value>> {
        if !path.trim_start_matches('/').starts_with("v2/") {
            bail!("Only Webex Contact Center v2 list APIs are allowed (got {path})");
        }

        let (first_items, first_page_count, first_total) = self.list_page(path, 0).await?;
        let mut pages = BTreeMap::new();
        let mut page_totals = BTreeMap::new();
        pages.insert(0usize, first_items);
        page_totals.insert(0usize, first_total);
        let mut page_count =
            first_page_count.or_else(|| first_total.map(|total| total.div_ceil(PAGE_SIZE).max(1)));

        // If the API omits pagination metadata, retain the safe sequential
        // discovery path. A short page is terminal only when metadata does not
        // explicitly advertise additional pages.
        if page_count.is_none() {
            if pages[&0].len() < PAGE_SIZE {
                return Ok(pages.remove(&0).unwrap_or_default());
            }
            for page in 1..MAX_PAGES {
                let (items, reported_pages, reported_total) = self.list_page(path, page).await?;
                page_totals.insert(page, reported_total);
                if let Some(reported) = reported_pages {
                    page_count = Some(page_count.unwrap_or(1).max(reported.max(1)));
                } else if let Some(total) = reported_total {
                    page_count = Some(total.div_ceil(PAGE_SIZE).max(1));
                }
                let short_page = items.len() < PAGE_SIZE;
                pages.insert(page, items);
                if let Some(expected_pages) = page_count {
                    if page + 1 >= expected_pages {
                        break;
                    }
                } else if short_page {
                    break;
                }
            }
            if page_count.is_none() && pages.len() == MAX_PAGES {
                bail!("Webex API pagination exceeded {MAX_PAGES} pages for {path}");
            }
        } else {
            let mut next_page = 1usize;
            let mut tasks = tokio::task::JoinSet::new();
            while next_page < page_count.unwrap_or(1) || !tasks.is_empty() {
                while tasks.len() < 8 && next_page < page_count.unwrap_or(1) {
                    let client = self.clone();
                    let resource = path.to_string();
                    let page = next_page;
                    tasks.spawn(async move {
                        let result = client.list_page(&resource, page).await;
                        (page, result)
                    });
                    next_page += 1;
                }

                let joined = tasks
                    .join_next()
                    .await
                    .context("WxCC pagination worker set ended unexpectedly")?;
                let (page, result) = joined.context("WxCC pagination worker panicked")?;
                let (items, reported_pages, reported_total) = result?;
                pages.insert(page, items);
                page_totals.insert(page, reported_total);

                if let Some(reported) = reported_pages {
                    page_count = Some(page_count.unwrap_or(1).max(reported));
                }
                if let Some(total) = reported_total {
                    let reported_pages = total.div_ceil(PAGE_SIZE).max(1);
                    page_count = Some(page_count.unwrap_or(1).max(reported_pages));
                }
                let expected = page_count.unwrap_or(1);
                anyhow::ensure!(
                    expected <= MAX_PAGES,
                    "Webex API pagination for {path} requires {expected} pages, exceeding the safety limit {MAX_PAGES}"
                );
            }
        }

        let expected_pages = page_count.unwrap_or(pages.len());
        anyhow::ensure!(
            pages.len() == expected_pages
                && (0..expected_pages).all(|page| pages.contains_key(&page)),
            "Webex API pagination for {path} is incomplete: fetched {} of {} pages",
            pages.len(),
            expected_pages
        );

        let mut all = Vec::new();
        let mut seen_ids = HashSet::new();
        let mut raw_count = 0usize;
        for page in 0..expected_pages {
            let items = pages.get(&page).with_context(|| {
                format!("Webex API pagination for {path} is missing page {page}")
            })?;
            raw_count = raw_count.saturating_add(items.len());
            for item in items {
                let id = id_at(item);
                if id.is_empty() || seen_ids.insert(id) {
                    all.push(item.clone());
                }
            }
        }

        let reported_total = page_totals.values().filter_map(|total| *total).max();
        if let Some(total) = reported_total {
            anyhow::ensure!(
                raw_count == total && all.len() == total,
                "Webex API pagination for {path} fetched {raw_count} raw and {} unique records, but the maximum reported total was {total}",
                all.len()
            );
        }
        tracing::info!(
            resource = path,
            pages = expected_pages,
            records = all.len(),
            "Webex API list pagination completed"
        );
        Ok(all)
    }
}

fn pagination_usize(value: &Value, paths: &[&str]) -> Option<usize> {
    paths.iter().find_map(|path| {
        value.pointer(path).and_then(|value| {
            value
                .as_u64()
                .and_then(|number| usize::try_from(number).ok())
                .or_else(|| value.as_str().and_then(|text| text.parse::<usize>().ok()))
        })
    })
}

fn response_total_pages(value: &Value) -> Option<usize> {
    pagination_usize(
        value,
        &[
            "/meta/totalPages",
            "/metadata/totalPages",
            "/totalPages",
            "/total_pages",
            "/pageCount",
            "/page_count",
        ],
    )
    .map(|pages| pages.max(1))
}

fn response_total_records(value: &Value) -> Option<usize> {
    pagination_usize(
        value,
        &[
            "/meta/totalRecords",
            "/metadata/totalRecords",
            "/totalRecords",
            "/total_records",
            "/totalElements",
            "/total_elements",
            "/total",
        ],
    )
}

#[cfg(test)]
mod pagination_metadata_tests {
    use super::{response_total_pages, response_total_records};
    use serde_json::json;

    #[test]
    fn reads_wxcc_pagination_metadata_from_supported_envelopes() {
        let response = json!({
            "meta": {"totalPages": 9, "totalRecords": 824},
            "data": []
        });
        assert_eq!(response_total_pages(&response), Some(9));
        assert_eq!(response_total_records(&response), Some(824));

        let alternate = json!({
            "total_pages": "3",
            "total_records": "250",
            "items": []
        });
        assert_eq!(response_total_pages(&alternate), Some(3));
        assert_eq!(response_total_records(&alternate), Some(250));
    }

    #[test]
    fn missing_pagination_metadata_is_not_guessed() {
        let response = json!({"data": [{"id": "one"}]});
        assert_eq!(response_total_pages(&response), None);
        assert_eq!(response_total_records(&response), None);
    }
}

fn response_resource(value: Value) -> Value {
    value
        .get("data")
        .filter(|data| data.is_object())
        .cloned()
        .unwrap_or(value)
}

fn response_items(value: Value) -> Option<Vec<Value>> {
    if let Some(items) = value.as_array() {
        return Some(items.clone());
    }
    let object = value.as_object()?;
    for key in ["data", "items", "content", "results"] {
        if let Some(items) = object.get(key).and_then(Value::as_array) {
            return Some(items.clone());
        }
    }
    None
}

fn value_at<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter()
        .find_map(|key| value.get(*key).filter(|v| !v.is_null()))
}

fn text_at(value: &Value, keys: &[&str]) -> String {
    value_at(value, keys)
        .map(|v| match v {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            Value::Bool(b) => b.to_string(),
            _ => String::new(),
        })
        .unwrap_or_default()
}

fn id_at(value: &Value) -> String {
    text_at(
        value,
        &["id", "userId", "ciUserId", "queueId", "teamId", "siteId"],
    )
}

fn display_name(value: &Value) -> String {
    let direct = text_at(
        value,
        &[
            "name",
            "displayName",
            "userName",
            "agentName",
            "queueName",
            "siteName",
            "teamName",
            "skillProfileName",
        ],
    );
    if !direct.is_empty() {
        return direct;
    }
    [
        text_at(value, &["firstName", "first_name"]),
        text_at(value, &["lastName", "last_name"]),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" ")
}

fn array_at<'a>(value: &'a Value, keys: &[&str]) -> &'a [Value] {
    value_at(value, keys)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn ids_from(value: &Value, keys: &[&str]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut ids = Vec::new();
    for key in keys {
        for item in value
            .get(*key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let id = if item.is_object() {
                id_at(item)
            } else {
                item.as_str().unwrap_or_default().to_string()
            };
            if !id.is_empty() && seen.insert(id.clone()) {
                ids.push(id);
            }
        }
    }
    ids
}

fn date_value(value: &Value, keys: &[&str]) -> String {
    let Some(raw) = value_at(value, keys) else {
        return String::new();
    };
    if let Some(number) = raw.as_i64() {
        let millis = if (-100_000_000_000..100_000_000_000).contains(&number) {
            number.saturating_mul(1000)
        } else {
            number
        };
        return Timestamp::from_millisecond(millis)
            .map(|date| date.display_with_offset(jiff::tz::Offset::UTC).to_string())
            .unwrap_or_else(|_| raw.to_string());
    }
    raw.as_str().unwrap_or_default().to_string()
}

fn skill_set(value: &Value) -> String {
    let mut entries = Vec::new();
    for key in [
        "skills",
        "skillProfileSkills",
        "skillSet",
        "skillSets",
        "dynamicSkills",
        "activeSkills",
        "activeEnumSkills",
    ] {
        for skill in array_at(value, &[key]) {
            let name = text_at(skill, &["skillName", "enumSkillName", "name", "label"]);
            let skill_value = text_at(
                skill,
                &[
                    "skillValue",
                    "value",
                    "proficiency",
                    "textValue",
                    "booleanValue",
                    "proficiencyValue",
                    "enumSkillValue",
                    "enumSkillValues",
                ],
            );
            let kind = text_at(skill, &["skillType", "type"]);
            let mut entry = if name.is_empty() {
                skill_value.clone()
            } else {
                name
            };
            if !skill_value.is_empty() && !entry.is_empty() {
                entry.push('=');
                entry.push_str(&skill_value);
            }
            if !kind.is_empty() && !entry.is_empty() {
                entry.push_str(" [");
                entry.push_str(&kind);
                entry.push(']');
            }
            if !entry.is_empty() {
                let entry = entry.replace(';', ",");
                if !entries.contains(&entry) {
                    entries.push(entry);
                }
            }
        }
    }
    entries.join("; ")
}

fn team_member_ids(detail: Option<&Value>, summary: &Value) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut ids = Vec::new();
    for source in detail.into_iter().chain(std::iter::once(summary)) {
        for id in ids_from(source, &["userIds", "users", "members"]) {
            if seen.insert(id.clone()) {
                ids.push(id);
            }
        }
    }
    ids
}

fn queue_team_ids(queue: &Value) -> Vec<String> {
    let mut ids = HashSet::new();
    for group in array_at(queue, &["callDistributionGroups", "distributionGroups"]) {
        for key in ["teamId", "teamID"] {
            let id = text_at(group, &[key]);
            if !id.is_empty() {
                ids.insert(id);
            }
        }
        ids.extend(ids_from(group, &["teamIds", "teams"]));
    }
    ids.into_iter().collect()
}

#[derive(Debug, Clone, Default)]
struct Member {
    id: String,
    email: String,
    name: String,
    site_id: String,
    site_name: String,
    skill_profile_id: String,
    skill_profile_name: String,
    skills: String,
    last_login: String,
    created_at: String,
    skill_queue_ids: HashSet<String>,
}

#[derive(Debug, Clone)]
struct Queue {
    id: String,
    name: String,
    queue_type: String,
    site_id: String,
    site_name: String,
    member_ids: HashSet<String>,
}

trait OrElseEmpty {
    fn or_else_empty(self, fallback: impl FnOnce() -> String) -> String;
}
impl OrElseEmpty for String {
    fn or_else_empty(self, fallback: impl FnOnce() -> String) -> String {
        if self.is_empty() {
            fallback()
        } else {
            self
        }
    }
}

fn merge_member_details(
    base: &Value,
    detail: Option<&Value>,
    site_names: &HashMap<String, String>,
    profiles: &HashMap<String, String>,
) -> Member {
    let detail = detail.unwrap_or(base);
    let id = text_at(base, &["id", "userId", "ciUserId"]);
    let site_id = text_at(detail, &["siteId", "siteID"]);
    let profile_id = text_at(detail, &["skillProfileId", "skillProfileID"]);
    Member {
        id,
        email: text_at(detail, &["email", "emailAddress", "mail"])
            .or_else_empty(|| text_at(base, &["email", "emailAddress", "mail"])),
        name: display_name(detail).or_else_empty(|| display_name(base)),
        site_id: site_id.clone(),
        site_name: text_at(detail, &["siteName"])
            .or_else_empty(|| site_names.get(&site_id).cloned().unwrap_or_default()),
        skill_profile_id: profile_id.clone(),
        skill_profile_name: text_at(detail, &["skillProfileName"])
            .or_else_empty(|| profiles.get(&profile_id).cloned().unwrap_or_default()),
        skills: skill_set(detail),
        last_login: date_value(
            detail,
            &[
                "lastLoginTime",
                "lastLogin",
                "lastLoginAt",
                "lastLoggedInTime",
            ],
        ),
        created_at: date_value(detail, &["createdTime", "createdAt", "createdDate"]),
        skill_queue_ids: HashSet::new(),
    }
}

fn flatten_json_fields(prefix: &str, value: &Value, fields: &mut BTreeMap<String, String>) {
    match value {
        Value::Object(object) if !object.is_empty() => {
            for (key, child) in object {
                let key = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                flatten_json_fields(&key, child, fields);
            }
        }
        Value::Object(_) | Value::Array(_) => {
            fields.insert(
                prefix.to_string(),
                serde_json::to_string(value).unwrap_or_default(),
            );
        }
        Value::String(value) => {
            fields.insert(prefix.to_string(), value.clone());
        }
        Value::Null => {
            fields.insert(prefix.to_string(), String::new());
        }
        _ => {
            fields.insert(prefix.to_string(), value.to_string());
        }
    }
}

fn merge_json_objects(base: &Value, detail: &Value) -> Value {
    match (base, detail) {
        (Value::Object(base), Value::Object(detail)) => {
            let mut merged = base.clone();
            for (key, value) in detail {
                let combined = merged
                    .get(key)
                    .map(|existing| merge_json_objects(existing, value))
                    .unwrap_or_else(|| value.clone());
                merged.insert(key.clone(), combined);
            }
            Value::Object(merged)
        }
        (_, detail) => detail.clone(),
    }
}

fn build_users_csv(
    users: &[Value],
    user_details: &HashMap<String, Value>,
    user_detail_errors: &HashMap<String, String>,
    members: &HashMap<String, Member>,
    team_members: &HashMap<String, HashSet<String>>,
    team_names: &HashMap<String, String>,
    queue_rows: &[Queue],
) -> Result<(Vec<u8>, usize)> {
    let mut rows = Vec::with_capacity(users.len());
    let mut all_headers = BTreeSet::new();

    for user in users {
        let user_id = text_at(user, &["id", "userId", "ciUserId", "ciUserID"]);
        let ci_id = text_at(user, &["ciUserId", "ciUserID"]);
        let detail = user_details.get(&user_id);
        let member = members.get(&user_id);
        let mut fields = BTreeMap::new();

        fields.insert("collection.user_id".to_string(), user_id.clone());
        fields.insert(
            "collection.detail_status".to_string(),
            if detail.is_some() {
                "success".to_string()
            } else if user_detail_errors.contains_key(&user_id) {
                "failed".to_string()
            } else {
                "not_requested".to_string()
            },
        );
        fields.insert(
            "collection.detail_error".to_string(),
            user_detail_errors
                .get(&user_id)
                .cloned()
                .unwrap_or_default(),
        );
        fields.insert(
            "collection.raw_list_json".to_string(),
            serde_json::to_string(user).unwrap_or_default(),
        );
        fields.insert(
            "collection.raw_detail_json".to_string(),
            detail
                .map(serde_json::to_string)
                .transpose()?
                .unwrap_or_default(),
        );

        flatten_json_fields("list", user, &mut fields);
        if let Some(detail) = detail {
            flatten_json_fields("detail", detail, &mut fields);
            flatten_json_fields("user", &merge_json_objects(user, detail), &mut fields);
        } else {
            flatten_json_fields("user", user, &mut fields);
        }

        let team_ids = team_members
            .iter()
            .filter(|(_, ids)| ids.contains(&user_id))
            .map(|(id, _)| id.clone())
            .collect::<BTreeSet<_>>();
        let team_labels = team_ids
            .iter()
            .map(|id| {
                team_names
                    .get(id)
                    .filter(|name| !name.is_empty())
                    .map(|name| format!("{id}:{name}"))
                    .unwrap_or_else(|| id.clone())
            })
            .collect::<Vec<_>>();
        let queue_ids = queue_rows
            .iter()
            .filter(|queue| queue.member_ids.contains(&user_id))
            .map(|queue| queue.id.clone())
            .filter(|id| !id.is_empty())
            .collect::<BTreeSet<_>>();
        let queue_labels = queue_rows
            .iter()
            .filter(|queue| queue.member_ids.contains(&user_id))
            .map(|queue| {
                if queue.name.is_empty() {
                    queue.id.clone()
                } else {
                    format!("{}:{}", queue.id, queue.name)
                }
            })
            .collect::<BTreeSet<_>>();
        let skill_queue_ids = member
            .map(|member| {
                member
                    .skill_queue_ids
                    .iter()
                    .cloned()
                    .collect::<BTreeSet<_>>()
            })
            .unwrap_or_default();

        fields.insert(
            "collection.team_ids".to_string(),
            team_ids.into_iter().collect::<Vec<_>>().join(";"),
        );
        fields.insert("collection.team_names".to_string(), team_labels.join(";"));
        fields.insert(
            "collection.queue_ids".to_string(),
            queue_ids.into_iter().collect::<Vec<_>>().join(";"),
        );
        fields.insert(
            "collection.queue_names".to_string(),
            queue_labels.into_iter().collect::<Vec<_>>().join(";"),
        );
        fields.insert(
            "collection.skill_based_queue_ids".to_string(),
            skill_queue_ids.into_iter().collect::<Vec<_>>().join(";"),
        );
        fields.insert("collection.ci_user_id".to_string(), ci_id);
        fields.insert(
            "collection.site_id".to_string(),
            member
                .map(|value| value.site_id.clone())
                .unwrap_or_default(),
        );
        fields.insert(
            "collection.site_name".to_string(),
            member
                .map(|value| value.site_name.clone())
                .unwrap_or_default(),
        );
        fields.insert(
            "collection.skill_profile_id".to_string(),
            member
                .map(|value| value.skill_profile_id.clone())
                .unwrap_or_default(),
        );
        fields.insert(
            "collection.skill_profile_name".to_string(),
            member
                .map(|value| value.skill_profile_name.clone())
                .unwrap_or_default(),
        );
        fields.insert(
            "collection.skill_sets".to_string(),
            member.map(|value| value.skills.clone()).unwrap_or_default(),
        );
        fields.insert(
            "collection.last_login".to_string(),
            member
                .map(|value| value.last_login.clone())
                .unwrap_or_default(),
        );
        fields.insert(
            "collection.created_at".to_string(),
            member
                .map(|value| value.created_at.clone())
                .unwrap_or_default(),
        );

        all_headers.extend(fields.keys().cloned());
        rows.push((user_id, fields));
    }

    rows.sort_by(|left, right| left.0.cmp(&right.0));
    let headers = all_headers.into_iter().collect::<Vec<_>>();
    let mut writer = csv::WriterBuilder::new()
        .has_headers(false)
        .from_writer(Vec::new());
    writer.write_record(&headers)?;
    for (_, fields) in &rows {
        writer.write_record(
            headers
                .iter()
                .map(|header| fields.get(header).map(String::as_str).unwrap_or_default()),
        )?;
    }
    Ok((
        writer
            .into_inner()
            .context("Failed to finalize users CSV output")?,
        rows.len(),
    ))
}

pub fn users_output_path(output_path: &Path) -> std::path::PathBuf {
    let parent = output_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let filename = if output_path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("wxcc_users.csv"))
    {
        "wxcc_users_details.csv"
    } else {
        "wxcc_users.csv"
    };
    parent.join(filename)
}

async fn write_csv_with_bom(output_path: &Path, csv_bytes: &[u8]) -> Result<()> {
    if let Some(parent) = output_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        tokio::fs::create_dir_all(parent)
            .await
            .with_context(|| format!("Failed to create output directory {}", parent.display()))?;
    }
    let mut output = Vec::with_capacity(csv_bytes.len() + 3);
    output.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    output.extend_from_slice(csv_bytes);
    tokio::fs::write(output_path, output)
        .await
        .with_context(|| format!("Failed to write CSV output to {}", output_path.display()))?;
    Ok(())
}

fn build_csv(
    queue_rows: &[Queue],
    members: &HashMap<String, Member>,
    site_names: &HashMap<String, String>,
) -> Result<(Vec<u8>, usize)> {
    let mut writer = csv::WriterBuilder::new()
        .has_headers(true)
        .from_writer(Vec::new());
    writer.write_record([
        "site_id",
        "site_name",
        "queue_id",
        "queue_name",
        "queue_type",
        "member_id",
        "member_email",
        "member_name",
        "member_skill_profile_id",
        "member_skill_profile_name",
        "member_skill_sets",
        "member_last_login",
        "member_created_at",
    ])?;
    let mut row_count = 0usize;
    for queue in queue_rows {
        if queue.member_ids.is_empty() {
            writer.write_record([
                queue.site_id.as_str(),
                queue.site_name.as_str(),
                queue.id.as_str(),
                queue.name.as_str(),
                queue.queue_type.as_str(),
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
            ])?;
            row_count += 1;
            continue;
        }
        for member_id in &queue.member_ids {
            let Some(member) = members.get(member_id) else {
                continue;
            };
            let site_id = if queue.site_id.is_empty() {
                member.site_id.clone()
            } else {
                queue.site_id.clone()
            };
            let site_name = if !queue.site_name.is_empty() {
                queue.site_name.clone()
            } else if !member.site_name.is_empty() {
                member.site_name.clone()
            } else {
                site_names.get(&site_id).cloned().unwrap_or_default()
            };
            writer.write_record([
                site_id.as_str(),
                site_name.as_str(),
                queue.id.as_str(),
                queue.name.as_str(),
                queue.queue_type.as_str(),
                member.id.as_str(),
                member.email.as_str(),
                member.name.as_str(),
                member.skill_profile_id.as_str(),
                member.skill_profile_name.as_str(),
                member.skills.as_str(),
                member.last_login.as_str(),
                member.created_at.as_str(),
            ])?;
            row_count += 1;
        }
    }
    Ok((
        writer
            .into_inner()
            .context("Failed to finalize CSV output")?,
        row_count,
    ))
}

/// Return the complete Contact Center inventory as structured JSON for Runner.
///
/// This intentionally represents WxCC resources only; it is not the Webex organization
/// directory. Organization-wide Webex identities and licensing use separate Admin APIs.
pub async fn collect_inventory(config_path: &Path, mut config: WxccConfig) -> Result<Value> {
    config.validate(true)?;
    if !config
        .scopes
        .iter()
        .any(|scope| scope == "cjp:config_read" || scope == "cjp:config")
    {
        bail!("Add cjp:config_read to scopes in wxcc_config.json and authorize again");
    }
    if config.org_id.trim().is_empty() {
        bail!("org_id must be configured before Contact Center inventory");
    }
    if config.api_base_url.trim().is_empty() {
        bail!("api_base_url must be configured before Contact Center inventory");
    }
    let now = Timestamp::now().as_second();
    if config
        .access_token
        .as_deref()
        .unwrap_or_default()
        .is_empty()
        || config.access_token_expires_at.unwrap_or_default() <= now + 300
    {
        auth::refresh_token(config_path, config.clone())
            .await
            .context("Contact Center access token refresh failed")?;
        config = WxccConfig::load(&config_path.to_string_lossy())?;
    }
    let api = ApiClient::new(&config)?;
    let (sites, teams, skill_profiles, users, queues, agent_profiles, multimedia_profiles) = tokio::try_join!(
        api.list("v2/site"),
        api.list("v2/team"),
        api.list("v2/skill-profile"),
        api.list("v2/user"),
        api.list("v2/contact-service-queue"),
        api.list("v2/agent-profile"),
        api.list("v2/multimedia-profile"),
    )?;
    let counts = serde_json::json!({
        "sites": sites.len(),
        "teams": teams.len(),
        "skill_profiles": skill_profiles.len(),
        "users": users.len(),
        "queues": queues.len(),
        "agent_profiles": agent_profiles.len(),
        "multimedia_profiles": multimedia_profiles.len(),
    });
    Ok(serde_json::json!({
        "directory": "wxcc-contact-center",
        "counts": counts,
        "sites": sites,
        "teams": teams,
        "skill_profiles": skill_profiles,
        "users": users,
        "queues": queues,
        "agent_profiles": agent_profiles,
        "multimedia_profiles": multimedia_profiles,
    }))
}

/// Fetch a complete WxCC user resource by ID. List APIs omit some relationship arrays.
pub async fn get_wxcc_user(
    config_path: &Path,
    mut config: WxccConfig,
    user_id: &str,
) -> Result<Value> {
    config.validate(true)?;
    if !config
        .scopes
        .iter()
        .any(|scope| scope == "cjp:config_read" || scope == "cjp:config")
    {
        bail!("Add cjp:config_read to wxcc_config.json and authorize again");
    }
    let user_id = user_id.trim();
    if user_id.is_empty() || user_id.contains('/') || user_id.chars().any(char::is_control) {
        bail!("A valid WxCC user ID is required");
    }
    if config.org_id.trim().is_empty() || config.api_base_url.trim().is_empty() {
        bail!("org_id and api_base_url must be configured before WxCC user operations");
    }
    if config
        .access_token
        .as_deref()
        .unwrap_or_default()
        .is_empty()
        || config.access_token_expires_at.unwrap_or_default() <= Timestamp::now().as_second() + 300
    {
        auth::refresh_token(config_path, config.clone())
            .await
            .context("Contact Center access token refresh failed")?;
        config = WxccConfig::load(&config_path.to_string_lossy())?;
    }
    let api = ApiClient::new(&config)?;
    api.get(&format!("user/{}", urlencoding::encode(user_id)))
        .await
}

async fn ensure_wxcc_catalog_id(api: &ApiClient, resource: &str, id: &str) -> Result<()> {
    let items = api.list(resource).await?;
    if !items
        .iter()
        .any(|item| item.get("id").and_then(Value::as_str) == Some(id))
    {
        bail!("Selected ID is not present in the current {resource} catalog");
    }
    Ok(())
}

fn apply_wxcc_user_update(user: &mut Value, payload: &Value) -> Result<()> {
    let allowed = [
        "user_id",
        "active",
        "site_id",
        "team_ids",
        "skill_profile_id",
        "agent_profile_id",
        "multimedia_profile_id",
        "contact_center_enabled",
        "agent_capabilities_enabled",
        "supervisor_capabilities_enabled",
    ];
    if let Some(key) = payload
        .as_object()
        .and_then(|object| object.keys().find(|key| !allowed.contains(&key.as_str())))
    {
        bail!("Unsupported WxCC user update field: {key}");
    }
    if payload.as_object().is_none_or(|object| object.len() <= 1) {
        bail!("At least one WxCC user assignment field is required");
    }

    for (source, target) in [
        ("site_id", "siteId"),
        ("skill_profile_id", "skillProfileId"),
        ("agent_profile_id", "agentProfileId"),
        ("multimedia_profile_id", "multimediaProfileId"),
    ] {
        if let Some(value) = payload.get(source) {
            let value = value
                .as_str()
                .context("WxCC profile and site IDs must be strings")?
                .trim();
            if value.is_empty() {
                bail!("{source} cannot be empty");
            }
            user[target] = Value::String(value.to_string());
        }
    }

    if let Some(value) = payload.get("team_ids") {
        let ids = value
            .as_array()
            .context("team_ids must be an array")?
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_string)
                    .context("Every team ID must be a string")
            })
            .collect::<Result<Vec<_>>>()?;
        if ids.iter().any(|id| id.trim().is_empty()) {
            bail!("team_ids cannot contain empty values");
        }
        user["teamIds"] = serde_json::json!(ids);
    }

    if let Some(value) = payload.get("active") {
        user["active"] = Value::Bool(value.as_bool().context("active must be a boolean")?);
    }

    for (source, target) in [
        ("contact_center_enabled", "contactCenterEnabled"),
        ("agent_capabilities_enabled", "agentCapabilitiesEnabled"),
        (
            "supervisor_capabilities_enabled",
            "supervisorCapabilitiesEnabled",
        ),
    ] {
        if let Some(value) = payload.get(source) {
            user[target] = Value::Bool(
                value
                    .as_bool()
                    .context("WxCC capability fields must be booleans")?,
            );
        }
    }

    if user
        .get("agentCapabilitiesEnabled")
        .and_then(Value::as_bool)
        == Some(true)
    {
        let site_id = user
            .get("siteId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        if site_id.is_empty() {
            bail!("Enabling Agent Capabilities requires a Site");
        }
        let team_ids = user.get("teamIds").and_then(Value::as_array);
        if team_ids.is_none_or(|ids| {
            ids.is_empty()
                || ids
                    .iter()
                    .all(|id| id.as_str().is_none_or(|value| value.trim().is_empty()))
        }) {
            bail!("Enabling Agent Capabilities requires at least one Team");
        }
        let agent_profile_id = user
            .get("agentProfileId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        if agent_profile_id.is_empty() {
            bail!("Enabling Agent Capabilities requires an Agent Profile");
        }
    }

    if user.get("contactCenterEnabled").and_then(Value::as_bool) == Some(true)
        && user
            .get("agentCapabilitiesEnabled")
            .and_then(Value::as_bool)
            != Some(true)
        && user
            .get("supervisorCapabilitiesEnabled")
            .and_then(Value::as_bool)
            != Some(true)
    {
        bail!("Enabling Contact Center requires agent_capabilities_enabled or supervisor_capabilities_enabled to be true");
    }
    Ok(())
}

/// Update WxCC assignments using the full resource returned by Get User by ID.
pub async fn update_wxcc_user(
    config_path: &Path,
    mut config: WxccConfig,
    payload: &Value,
) -> Result<Value> {
    config.validate(true)?;
    if !config
        .scopes
        .iter()
        .any(|scope| scope == "cjp:config_write" || scope == "cjp:config")
    {
        bail!("Add cjp:config_write to wxcc_config.json and authorize again");
    }
    let user_id = payload
        .get("user_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if user_id.is_empty() || user_id.contains('/') || user_id.chars().any(char::is_control) {
        bail!("A valid WxCC user ID is required");
    }
    if config.org_id.trim().is_empty() || config.api_base_url.trim().is_empty() {
        bail!("org_id and api_base_url must be configured before WxCC user operations");
    }
    if config
        .access_token
        .as_deref()
        .unwrap_or_default()
        .is_empty()
        || config.access_token_expires_at.unwrap_or_default() <= Timestamp::now().as_second() + 300
    {
        auth::refresh_token(config_path, config.clone())
            .await
            .context("Contact Center access token refresh failed")?;
        config = WxccConfig::load(&config_path.to_string_lossy())?;
    }
    let api = ApiClient::new(&config)?;
    let encoded_user_id = urlencoding::encode(user_id);
    for (field, resource) in [
        ("site_id", "v2/site"),
        ("skill_profile_id", "v2/skill-profile"),
        ("agent_profile_id", "v2/agent-profile"),
        ("multimedia_profile_id", "v2/multimedia-profile"),
    ] {
        if let Some(id) = payload.get(field).and_then(Value::as_str) {
            ensure_wxcc_catalog_id(&api, resource, id.trim()).await?;
        }
    }
    if let Some(team_ids) = payload.get("team_ids").and_then(Value::as_array) {
        let teams = api.list("v2/team").await?;
        for team_id in team_ids.iter().filter_map(Value::as_str) {
            if !teams
                .iter()
                .any(|team| team.get("id").and_then(Value::as_str) == Some(team_id))
            {
                bail!("Selected team ID is not present in the current WxCC team catalog");
            }
        }
    }
    let mut user = api.get(&format!("user/{encoded_user_id}")).await?;
    apply_wxcc_user_update(&mut user, payload)?;
    let updated = api.put(&format!("user/{encoded_user_id}"), &user).await?;
    Ok(serde_json::json!({
        "updated": true,
        "user_id": user_id,
        "user": updated,
    }))
}

async fn fetch_webex_scim_users_page(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    start_index: usize,
    page_size: usize,
) -> Result<(Vec<Value>, Option<usize>)> {
    let mut retries = 0usize;
    loop {
        let started = std::time::Instant::now();
        let response = match client
            .get(base)
            .query(&[("startIndex", start_index), ("count", page_size)])
            .bearer_auth(token)
            .header(reqwest::header::ACCEPT, "application/scim+json")
            .send()
            .await
        {
            Ok(response) => response,
            Err(error) => {
                log_webex_http_exchange(
                    "GET",
                    "/identity/scim/v2/Users",
                    None,
                    started,
                    Some(serde_json::json!({"startIndex": start_index, "count": page_size})),
                    None,
                    "transport_error",
                    Some(error.to_string()),
                )
                .await;
                return Err(error).context("Webex SCIM user list request failed");
            }
        };
        let status = response.status();
        let retry_after = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let response_text = response
            .text()
            .await
            .context("Could not read Webex SCIM user list response")?;
        let page = serde_json::from_str::<Value>(&response_text).ok();
        log_webex_http_exchange(
            "GET",
            "/identity/scim/v2/Users",
            Some(status.as_u16()),
            started,
            Some(serde_json::json!({"startIndex": start_index, "count": page_size})),
            page.clone(),
            if status.is_success() {
                "success"
            } else if status.as_u16() == 429 {
                "rate_limited"
            } else {
                "http_error"
            },
            (!status.is_success()).then(|| format!("HTTP {}", status)),
        )
        .await;

        if status.as_u16() == 429 && retries < MAX_RATE_LIMIT_RETRIES {
            let delay = rate_limit_retry_delay(retry_after.as_deref(), retries);
            tracing::warn!(
                start_index,
                retry = retries + 1,
                max_retries = MAX_RATE_LIMIT_RETRIES,
                delay_seconds = delay.as_secs(),
                "Webex SCIM rate limit reached; retrying user page"
            );
            tokio::time::sleep(delay).await;
            retries += 1;
            continue;
        }
        if !status.is_success() {
            bail!(
                "Webex SCIM user list request was rejected with HTTP {}",
                status
            );
        }
        let page = page.context("Webex SCIM returned invalid JSON")?;
        let resources = page
            .get("Resources")
            .and_then(Value::as_array)
            .context("Webex SCIM response did not contain a Resources array")?
            .clone();
        let total_results = page
            .get("totalResults")
            .and_then(Value::as_u64)
            .and_then(|total| usize::try_from(total).ok());
        return Ok((resources, total_results));
    }
}

pub async fn collect_webex_org_users(config_path: &Path, mut config: WxccConfig) -> Result<Value> {
    config.validate(true)?;
    if !config
        .scopes
        .iter()
        .any(|scope| scope == "identity:people_read" || scope == "identity:people_rw")
    {
        bail!("Add identity:people_read or identity:people_rw to wxcc_config.json and authorize again");
    }
    if config.org_id.trim().is_empty() {
        bail!("org_id must be configured before Webex organization user inventory");
    }
    let now = Timestamp::now().as_second();
    if config
        .access_token
        .as_deref()
        .unwrap_or_default()
        .is_empty()
        || config.access_token_expires_at.unwrap_or_default() <= now + 300
    {
        auth::refresh_token(config_path, config.clone())
            .await
            .context("Webex access token refresh failed")?;
        config = WxccConfig::load(&config_path.to_string_lossy())?;
    }
    let token = config
        .access_token
        .as_deref()
        .filter(|token| !token.is_empty())
        .context("No Webex access token is available")?
        .to_string();
    let org_id = urlencoding::encode(config.org_id.trim());
    let base = format!("https://webexapis.com/identity/scim/{org_id}/v2/Users");
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .build()
        .context("Failed to create Webex SCIM HTTP client")?;
    const PAGE_SIZE: usize = 100;
    const MAX_SCIM_PAGES: usize = 10_000;

    let (first_users, first_total) =
        fetch_webex_scim_users_page(&client, &base, &token, 1, PAGE_SIZE).await?;
    let mut pages = BTreeMap::new();
    let mut page_totals = BTreeMap::new();
    pages.insert(0usize, first_users);
    page_totals.insert(0usize, first_total);
    let mut page_count = first_total.map(|total| total.div_ceil(PAGE_SIZE).max(1));

    if page_count.is_none() {
        if pages[&0].len() < PAGE_SIZE {
            let users = pages.remove(&0).unwrap_or_default();
            return Ok(serde_json::json!({
                "directory": "webex-organization",
                "count": users.len(),
                "total_results": first_total,
                "users": users
            }));
        }
        for page in 1..MAX_SCIM_PAGES {
            let start_index = 1usize.saturating_add(page.saturating_mul(PAGE_SIZE));
            let (users, reported_total) =
                fetch_webex_scim_users_page(&client, &base, &token, start_index, PAGE_SIZE).await?;
            page_totals.insert(page, reported_total);
            let short_page = users.len() < PAGE_SIZE;
            pages.insert(page, users);
            if let Some(total) = reported_total {
                page_count = Some(
                    page_count
                        .unwrap_or(1)
                        .max(total.div_ceil(PAGE_SIZE).max(1)),
                );
            }
            if page_count.is_some_and(|expected| page + 1 >= expected)
                || (page_count.is_none() && short_page)
            {
                break;
            }
        }
        if page_count.is_none() && pages.len() == MAX_SCIM_PAGES {
            bail!("Webex SCIM pagination exceeded {MAX_SCIM_PAGES} pages");
        }
    } else {
        let mut next_page = 1usize;
        let mut tasks = tokio::task::JoinSet::new();
        while next_page < page_count.unwrap_or(1) || !tasks.is_empty() {
            while tasks.len() < 8 && next_page < page_count.unwrap_or(1) {
                let client = client.clone();
                let base = base.clone();
                let token = token.clone();
                let page = next_page;
                let start_index = 1usize.saturating_add(page.saturating_mul(PAGE_SIZE));
                tasks.spawn(async move {
                    let result =
                        fetch_webex_scim_users_page(&client, &base, &token, start_index, PAGE_SIZE)
                            .await;
                    (page, result)
                });
                next_page += 1;
            }
            let joined = tasks
                .join_next()
                .await
                .context("Webex SCIM pagination worker set ended unexpectedly")?;
            let (page, result) = joined.context("Webex SCIM pagination worker panicked")?;
            let (users, reported_total) = result?;
            pages.insert(page, users);
            page_totals.insert(page, reported_total);
            if let Some(total) = reported_total {
                let reported_pages = total.div_ceil(PAGE_SIZE);
                page_count = Some(page_count.unwrap_or(1).max(reported_pages));
            }
            anyhow::ensure!(
                page_count.unwrap_or(1) <= MAX_SCIM_PAGES,
                "Webex SCIM pagination exceeded the safety limit of {MAX_SCIM_PAGES} pages"
            );
        }
    }

    let expected_pages = page_count.unwrap_or(pages.len());
    anyhow::ensure!(
        pages.len() == expected_pages && (0..expected_pages).all(|page| pages.contains_key(&page)),
        "Webex SCIM pagination is incomplete: fetched {} of {} pages",
        pages.len(),
        expected_pages
    );
    let total_results = page_totals.values().filter_map(|total| *total).max();
    let mut users = Vec::new();
    let mut seen_ids = HashSet::new();
    let mut raw_count = 0usize;
    for page in 0..expected_pages {
        let page_users = pages
            .get(&page)
            .with_context(|| format!("Webex SCIM pagination is missing page {page}"))?;
        raw_count = raw_count.saturating_add(page_users.len());
        for user in page_users {
            let id = user.get("id").and_then(Value::as_str).unwrap_or_default();
            if id.is_empty() || seen_ids.insert(id.to_string()) {
                users.push(user.clone());
            }
        }
    }
    if let Some(total) = total_results {
        anyhow::ensure!(
            raw_count == total && users.len() == total,
            "Webex SCIM pagination fetched {raw_count} raw and {} unique users, but the reconciled total is {total}",
            users.len()
        );
    }
    tracing::info!(
        pages = expected_pages,
        users = users.len(),
        total_results = total_results.unwrap_or(users.len()),
        "Webex SCIM parallel pagination completed"
    );
    Ok(serde_json::json!({
        "directory": "webex-organization",
        "count": users.len(),
        "total_results": total_results,
        "users": users
    }))
}

fn webex_scim_base(org_id: &str) -> String {
    format!(
        "https://webexapis.com/identity/scim/{}/v2/Users",
        urlencoding::encode(org_id.trim())
    )
}

async fn prepare_webex_scim(
    config_path: &Path,
    mut config: WxccConfig,
    write: bool,
) -> Result<(reqwest::Client, String, String)> {
    config.validate(true)?;
    let required_scope = if write {
        "identity:people_rw"
    } else {
        "identity:people_read"
    };
    let has_read_write = config
        .scopes
        .iter()
        .any(|scope| scope == "identity:people_rw");
    let has_required = config.scopes.iter().any(|scope| scope == required_scope);
    if !has_required && !(!write && has_read_write) {
        bail!("Add {required_scope} to wxcc_config.json and authorize again");
    }
    if config.org_id.trim().is_empty() {
        bail!("org_id must be configured before Webex SCIM operations");
    }
    let now = Timestamp::now().as_second();
    if config
        .access_token
        .as_deref()
        .unwrap_or_default()
        .is_empty()
        || config.access_token_expires_at.unwrap_or_default() <= now + 300
    {
        auth::refresh_token(config_path, config.clone())
            .await
            .context("Webex access token refresh failed")?;
        config = WxccConfig::load(&config_path.to_string_lossy())?;
    }
    let token = config
        .access_token
        .as_deref()
        .filter(|token| !token.is_empty())
        .context("No Webex access token is available")?
        .to_string();
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .build()
        .context("Failed to create Webex SCIM HTTP client")?;
    Ok((client, webex_scim_base(&config.org_id), token))
}

fn split_webex_full_name(full_name: &str) -> Result<(String, String)> {
    let words = full_name.split_whitespace().collect::<Vec<_>>();
    if words.is_empty() {
        bail!("full_name is required");
    }
    Ok((
        words.iter().take(2).copied().collect::<Vec<_>>().join(" "),
        words.iter().skip(2).copied().collect::<Vec<_>>().join(" "),
    ))
}

pub async fn create_webex_org_user(
    config_path: &Path,
    config: WxccConfig,
    payload: &Value,
) -> Result<Value> {
    let email = payload
        .get("email")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if email.is_empty() || !email.contains('@') || email.chars().any(char::is_whitespace) {
        bail!("A valid email is required");
    }
    let full_name = payload
        .get("full_name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let (given_name, family_name) = split_webex_full_name(full_name)?;
    let (client, base, token) = prepare_webex_scim(config_path, config, true).await?;

    let filter_email = email.replace('\\', "\\\\").replace('"', "\\\"");
    let duplicate_started = std::time::Instant::now();
    let existing_response = client
        .get(&base)
        .query(&[("filter", format!("userName eq \"{}\"", filter_email))])
        .bearer_auth(&token)
        .header(reqwest::header::ACCEPT, "application/scim+json")
        .send()
        .await
        .context("Webex SCIM duplicate check failed")?;
    let duplicate_status = existing_response.status();
    let duplicate_text = existing_response
        .text()
        .await
        .context("Webex SCIM duplicate check response could not be read")?;
    let existing = serde_json::from_str::<Value>(&duplicate_text).ok();
    log_webex_http_exchange(
        "GET",
        "/identity/scim/v2/Users",
        Some(duplicate_status.as_u16()),
        duplicate_started,
        Some(serde_json::json!({"filter": "userName eq [REDACTED]"})),
        existing.clone(),
        if duplicate_status.is_success() {
            "success"
        } else {
            "http_error"
        },
        (!duplicate_status.is_success()).then(|| format!("HTTP {}", duplicate_status)),
    )
    .await;
    if !duplicate_status.is_success() {
        bail!(
            "Webex SCIM duplicate check was rejected with HTTP {}",
            duplicate_status
        );
    }
    let existing = existing.context("Webex SCIM duplicate check returned invalid JSON")?;
    if let Some(user) = existing
        .get("Resources")
        .and_then(Value::as_array)
        .and_then(|users| {
            users.iter().find(|user| {
                user.get("userName")
                    .and_then(Value::as_str)
                    .is_some_and(|name| name.eq_ignore_ascii_case(email))
            })
        })
    {
        return Ok(serde_json::json!({"created": false, "already_exists": true, "user": user}));
    }

    let body = serde_json::json!({
        "schemas": ["urn:ietf:params:scim:schemas:core:2.0:User"],
        "userName": email,
        "name": {"givenName": given_name, "familyName": family_name},
        "displayName": full_name.trim(),
        "emails": [{"value": email, "type": "work", "primary": true}],
        "active": true,
    });
    let create_started = std::time::Instant::now();
    let response = client
        .post(&base)
        .bearer_auth(&token)
        .header(reqwest::header::ACCEPT, "application/scim+json")
        .header(reqwest::header::CONTENT_TYPE, "application/scim+json")
        .json(&body)
        .send()
        .await
        .context("outcome_unknown: Webex SCIM user creation request failed")?;
    let create_status = response.status();
    let create_text = response
        .text()
        .await
        .context("Webex SCIM create response could not be read")?;
    let user = serde_json::from_str::<Value>(&create_text).ok();
    log_webex_http_exchange(
        "POST",
        "/identity/scim/v2/Users",
        Some(create_status.as_u16()),
        create_started,
        Some(body.clone()),
        user.clone(),
        if create_status.is_success() {
            "success"
        } else {
            "http_error"
        },
        (!create_status.is_success()).then(|| format!("HTTP {}", create_status)),
    )
    .await;
    if !create_status.is_success() {
        bail!(
            "Webex SCIM rejected user creation with HTTP {}",
            create_status
        );
    }
    let user = user.context("Webex SCIM create response was invalid JSON")?;
    Ok(serde_json::json!({"created": true, "already_exists": false, "user": user}))
}

pub async fn update_webex_org_user(
    config_path: &Path,
    config: WxccConfig,
    payload: &Value,
) -> Result<Value> {
    let user_id = payload
        .get("user_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if user_id.is_empty() || user_id.contains('/') || user_id.chars().any(char::is_control) {
        bail!("A valid SCIM user_id is required");
    }
    let mut operations = Vec::new();
    for (key, path) in [
        ("first_name", "name.givenName"),
        ("last_name", "name.familyName"),
        ("display_name", "displayName"),
        ("title", "title"),
    ] {
        if let Some(value) = payload.get(key) {
            let value = value
                .as_str()
                .context("SCIM update fields must be strings")?;
            if value.trim().is_empty() {
                bail!("{key} cannot be empty");
            }
            operations
                .push(serde_json::json!({"op": "replace", "path": path, "value": value.trim()}));
        }
    }
    if operations.is_empty() {
        bail!("At least one supported Webex user field must be supplied");
    }
    let (client, base, token) = prepare_webex_scim(config_path, config, true).await?;
    let endpoint = format!("{}/{}", base, urlencoding::encode(user_id));
    let body = serde_json::json!({
        "schemas": ["urn:ietf:params:scim:api:messages:2.0:PatchOp"],
        "Operations": operations,
    });
    let update_started = std::time::Instant::now();
    let response = client
        .patch(&endpoint)
        .bearer_auth(&token)
        .header(reqwest::header::ACCEPT, "application/scim+json")
        .header(reqwest::header::CONTENT_TYPE, "application/scim+json")
        .json(&body)
        .send()
        .await
        .context("outcome_unknown: Webex SCIM user update request failed")?;
    let update_status = response.status();
    let update_text = response
        .text()
        .await
        .context("Webex SCIM update response could not be read")?;
    let user = serde_json::from_str::<Value>(&update_text).ok();
    log_webex_http_exchange(
        "PATCH",
        "/identity/scim/v2/Users/{user_id}",
        Some(update_status.as_u16()),
        update_started,
        Some(body.clone()),
        user.clone(),
        if update_status.is_success() {
            "success"
        } else {
            "http_error"
        },
        (!update_status.is_success()).then(|| format!("HTTP {}", update_status)),
    )
    .await;
    if !update_status.is_success() {
        bail!(
            "Webex SCIM rejected user update with HTTP {}",
            update_status
        );
    }
    let user = user.context("Webex SCIM update response was invalid JSON")?;
    Ok(serde_json::json!({"updated": true, "user": user}))
}

pub async fn set_webex_org_user_status(
    config_path: &Path,
    config: WxccConfig,
    payload: &Value,
) -> Result<Value> {
    let user_id = payload
        .get("user_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    let active = payload
        .get("active")
        .and_then(Value::as_bool)
        .context("active must be a boolean")?;
    if user_id.is_empty() || user_id.contains('/') || user_id.chars().any(char::is_control) {
        bail!("A valid SCIM user_id is required");
    }
    let (client, base, token) = prepare_webex_scim(config_path, config, true).await?;
    let endpoint = format!("{}/{}", base, urlencoding::encode(user_id));
    let body = serde_json::json!({
        "schemas": ["urn:ietf:params:scim:api:messages:2.0:PatchOp"],
        "Operations": [{"op": "replace", "path": "active", "value": active}],
    });
    let status_started = std::time::Instant::now();
    let response = client
        .patch(&endpoint)
        .bearer_auth(&token)
        .header(reqwest::header::ACCEPT, "application/scim+json")
        .header(reqwest::header::CONTENT_TYPE, "application/scim+json")
        .json(&body)
        .send()
        .await
        .context("outcome_unknown: Webex SCIM status request failed")?;
    let status_code = response.status();
    let status_text = response
        .text()
        .await
        .context("Webex SCIM status response could not be read")?;
    let user = serde_json::from_str::<Value>(&status_text).ok();
    log_webex_http_exchange(
        "PATCH",
        "/identity/scim/v2/Users/{user_id}",
        Some(status_code.as_u16()),
        status_started,
        Some(body.clone()),
        user.clone(),
        if status_code.is_success() {
            "success"
        } else {
            "http_error"
        },
        (!status_code.is_success()).then(|| format!("HTTP {}", status_code)),
    )
    .await;
    if !status_code.is_success() {
        bail!(
            "Webex SCIM rejected status change with HTTP {}",
            status_code
        );
    }
    let user = user.context("Webex SCIM status response was invalid JSON")?;
    Ok(serde_json::json!({"updated": true, "active": active, "user": user}))
}

fn build_webex_license_assignment_payload(
    email: &str,
    org_id: &str,
    license_ids: &[String],
) -> Result<Value> {
    let email = email.trim();
    if email.is_empty() || !email.contains('@') || email.chars().any(char::is_whitespace) {
        bail!("A valid email is required");
    }
    if license_ids.is_empty() {
        bail!("At least one license ID is required");
    }
    let mut seen = std::collections::HashSet::new();
    let licenses = license_ids
        .iter()
        .map(|id| {
            let id = id.trim();
            if id.is_empty() || !seen.insert(id.to_string()) {
                bail!("License IDs must be non-empty and unique");
            }
            Ok(serde_json::json!({"id": id, "operation": "add"}))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut body = serde_json::json!({
        "email": email,
        "licenses": licenses,
    });
    if !org_id.trim().is_empty() {
        body["orgId"] = Value::String(org_id.trim().to_string());
    }
    Ok(body)
}

/// Assign one or more existing Webex license IDs to an existing organization user.
pub async fn assign_webex_user_licenses(
    config_path: &Path,
    mut config: WxccConfig,
    payload: &Value,
) -> Result<Value> {
    config.validate(true)?;
    for scope in ["spark-admin:people_write", "spark-admin:licenses_read"] {
        if !config.scopes.iter().any(|configured| configured == scope) {
            bail!("Add {scope} to wxcc_config.json and authorize again");
        }
    }
    let email = payload
        .get("email")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    let license_ids = payload
        .get("license_ids")
        .and_then(Value::as_array)
        .context("license_ids must be an array")?
        .iter()
        .map(|value| {
            value
                .as_str()
                .map(|id| id.trim().to_string())
                .context("Every license ID must be a string")
        })
        .collect::<Result<Vec<_>>>()?;
    let body = build_webex_license_assignment_payload(email, "", &license_ids)?;

    let now = Timestamp::now().as_second();
    if config
        .access_token
        .as_deref()
        .unwrap_or_default()
        .is_empty()
        || config.access_token_expires_at.unwrap_or_default() <= now + 300
    {
        auth::refresh_token(config_path, config.clone())
            .await
            .context("Webex access token refresh failed")?;
        config = WxccConfig::load(&config_path.to_string_lossy())?;
    }
    let token = config
        .access_token
        .as_deref()
        .filter(|token| !token.is_empty())
        .context("No Webex access token is available")?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(90))
        .build()
        .context("Failed to create Webex Admin HTTP client")?;

    // The configured org_id is the Contact Center/Common Identity UUID, not the
    // base64 Webex Organization ID accepted by Admin API orgId query parameters.
    // Let the authorized admin token determine its organization here.
    let catalog_started = std::time::Instant::now();
    let catalog_response = client
        .get("https://webexapis.com/v1/licenses")
        .bearer_auth(token)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .context("Webex license catalog request failed")?;
    let catalog_status = catalog_response.status();
    let catalog_text = catalog_response
        .text()
        .await
        .context("Could not read Webex license catalog response")?;
    let catalog_value = serde_json::from_str::<Value>(&catalog_text).ok();
    log_webex_http_exchange(
        "GET",
        "/v1/licenses",
        Some(catalog_status.as_u16()),
        catalog_started,
        None,
        catalog_value.clone(),
        if catalog_status.is_success() {
            "success"
        } else {
            "http_error"
        },
        (!catalog_status.is_success()).then(|| format!("HTTP {}", catalog_status)),
    )
    .await;
    if !catalog_status.is_success() {
        bail!(
            "Webex license catalog request was rejected with HTTP {}",
            catalog_status
        );
    }
    let catalog = catalog_value.context("Webex license catalog returned invalid JSON")?;
    let available = catalog
        .get("items")
        .and_then(Value::as_array)
        .context("Webex license catalog did not contain an items array")?;
    for license_id in &license_ids {
        if !available
            .iter()
            .any(|item| item.get("id").and_then(Value::as_str) == Some(license_id))
        {
            bail!("License ID is not present in the organization's current license catalog");
        }
    }

    let assignment_started = std::time::Instant::now();
    let response = client
        .patch("https://webexapis.com/v1/licenses/users")
        .bearer_auth(token)
        .header(reqwest::header::ACCEPT, "application/json")
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .json(&body)
        .send()
        .await
        .context("outcome_unknown: Webex license assignment request failed")?;
    let status = response.status();
    let response_text = response
        .text()
        .await
        .context("Could not read Webex license assignment response")?;
    let response_value = serde_json::from_str::<Value>(&response_text).ok();
    log_webex_http_exchange(
        "PATCH",
        "/v1/licenses/users",
        Some(status.as_u16()),
        assignment_started,
        Some(body.clone()),
        response_value.clone(),
        if status.is_success() {
            "success"
        } else {
            "http_error"
        },
        (!status.is_success()).then(|| format!("HTTP {}", status)),
    )
    .await;
    if !status.is_success() {
        bail!(
            "Webex rejected the license assignment request with HTTP {}",
            status.as_u16()
        );
    }
    let result = response_value.context("Webex license assignment response was invalid JSON")?;
    Ok(serde_json::json!({
        "http_status": status.as_u16(),
        "partial_success": status.as_u16() == 206,
        "email": email,
        "requested_license_ids": license_ids,
        "verification_required": true,
        "response": result,
    }))
}

fn next_webex_page(link_header: &str) -> Option<String> {
    link_header.split(',').find_map(|part| {
        let (url, relation) = part.trim().split_once(';')?;
        if !relation.contains("rel=\"next\"") {
            return None;
        }
        let url = url.trim().strip_prefix('<')?.strip_suffix('>')?;
        let parsed = reqwest::Url::parse(url).ok()?;
        (parsed.scheme() == "https"
            && parsed.host_str() == Some("webexapis.com")
            && parsed.path().starts_with("/v1/"))
        .then(|| parsed.to_string())
    })
}

/// Read an organization-wide Webex Admin catalog using its documented read scope.
async fn collect_webex_admin_catalog(
    config_path: &Path,
    mut config: WxccConfig,
    resource: &str,
    required_scope: &str,
) -> Result<Value> {
    config.validate(true)?;
    if !config.scopes.iter().any(|scope| scope == required_scope) {
        bail!("Add {required_scope} to wxcc_config.json and authorize again");
    }
    if config
        .access_token
        .as_deref()
        .unwrap_or_default()
        .is_empty()
        || config.access_token_expires_at.unwrap_or_default() <= Timestamp::now().as_second() + 300
    {
        auth::refresh_token(config_path, config.clone())
            .await
            .context("Webex access token refresh failed")?;
        config = WxccConfig::load(&config_path.to_string_lossy())?;
    }
    let token = config
        .access_token
        .as_deref()
        .filter(|value| !value.is_empty())
        .context("No Webex access token is available")?;
    let mut next = Some(format!("https://webexapis.com/v1/{resource}?max=100"));
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .build()
        .context("Failed to create Webex Admin HTTP client")?;
    let mut items = Vec::new();
    let mut pages = 0usize;
    while let Some(url) = next.take() {
        if pages >= MAX_PAGES {
            bail!("Webex {resource} catalog exceeded the page limit");
        }
        let started = std::time::Instant::now();
        let response = client
            .get(&url)
            .bearer_auth(token)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .context("Webex Admin catalog request failed")?;
        let status = response.status();
        let link = response
            .headers()
            .get(reqwest::header::LINK)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let response_text = response
            .text()
            .await
            .context("Could not read Webex Admin catalog response")?;
        let response_value = serde_json::from_str::<Value>(&response_text).ok();
        log_webex_http_exchange(
            "GET",
            format!("/v1/{resource}").as_str(),
            Some(status.as_u16()),
            started,
            None,
            response_value.clone(),
            if status.is_success() {
                "success"
            } else {
                "http_error"
            },
            (!status.is_success()).then(|| format!("HTTP {}", status)),
        )
        .await;
        if !status.is_success() {
            bail!(
                "Webex Admin catalog request was rejected with HTTP {}",
                status
            );
        }
        let body = response_value.context("Webex Admin catalog returned invalid JSON")?;
        let page_items = body
            .get("items")
            .and_then(Value::as_array)
            .context("Webex Admin catalog response did not contain an items array")?;
        items.extend(page_items.iter().cloned());
        next = link.as_deref().and_then(next_webex_page);
        pages += 1;
    }
    Ok(serde_json::json!({
        "resource": resource,
        "count": items.len(),
        "items": items,
    }))
}

pub async fn collect_webex_locations(config_path: &Path, config: WxccConfig) -> Result<Value> {
    collect_webex_admin_catalog(
        config_path,
        config,
        "locations",
        "spark-admin:locations_read",
    )
    .await
}

pub async fn collect_webex_workspaces(config_path: &Path, config: WxccConfig) -> Result<Value> {
    collect_webex_admin_catalog(
        config_path,
        config,
        "workspaces",
        "spark-admin:workspaces_read",
    )
    .await
}

pub async fn collect_webex_places(config_path: &Path, config: WxccConfig) -> Result<Value> {
    collect_webex_admin_catalog(config_path, config, "places", "spark-admin:places_read").await
}

pub async fn collect_webex_licenses(config_path: &Path, mut config: WxccConfig) -> Result<Value> {
    config.validate(true)?;
    if !config
        .scopes
        .iter()
        .any(|scope| scope == "spark-admin:licenses_read")
    {
        bail!("Add spark-admin:licenses_read to wxcc_config.json and authorize again");
    }
    let now = Timestamp::now().as_second();
    if config
        .access_token
        .as_deref()
        .unwrap_or_default()
        .is_empty()
        || config.access_token_expires_at.unwrap_or_default() <= now + 300
    {
        auth::refresh_token(config_path, config.clone())
            .await
            .context("Webex access token refresh failed")?;
        config = WxccConfig::load(&config_path.to_string_lossy())?;
    }
    let token = config
        .access_token
        .as_deref()
        .filter(|token| !token.is_empty())
        .context("No Webex access token is available")?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .build()
        .context("Failed to create Webex Admin HTTP client")?;
    // The Admin API infers the organization from the authorized admin token.
    let started = std::time::Instant::now();
    let response = client
        .get("https://webexapis.com/v1/licenses")
        .bearer_auth(token)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .context("Webex license inventory request failed")?;
    let status = response.status();
    let response_text = response
        .text()
        .await
        .context("Could not read Webex license inventory response")?;
    let response_value = serde_json::from_str::<Value>(&response_text).ok();
    log_webex_http_exchange(
        "GET",
        "/v1/licenses",
        Some(status.as_u16()),
        started,
        None,
        response_value.clone(),
        if status.is_success() {
            "success"
        } else {
            "http_error"
        },
        (!status.is_success()).then(|| format!("HTTP {}", status)),
    )
    .await;
    if !status.is_success() {
        bail!(
            "Webex license inventory request was rejected with HTTP {}",
            status
        );
    }
    let value = response_value.context("Webex Licenses API returned invalid JSON")?;
    let items = value
        .get("items")
        .and_then(Value::as_array)
        .context("Webex Licenses API response did not contain an items array")?;
    Ok(serde_json::json!({
        "count": items.len(),
        "licenses": items,
    }))
}

pub async fn collect_to_csv(
    config_path: &Path,
    mut config: WxccConfig,
    output_path: &Path,
) -> Result<usize> {
    config.validate(true)?;
    if !config
        .scopes
        .iter()
        .any(|scope| scope == "cjp:config_read" || scope == "cjp:config")
    {
        bail!("Add cjp:config_read to scopes in wxcc_config.json and authorize again");
    }
    if config.org_id.trim().is_empty() {
        bail!("Set org_id in wxcc_config.json before collecting data");
    }
    if config.api_base_url.trim().is_empty() {
        bail!("Set api_base_url to your Webex Contact Center regional API base URL before collecting data");
    }
    let now = Timestamp::now().as_second();
    let token_expiry = config.access_token_expires_at.unwrap_or_default();
    if config
        .access_token
        .as_deref()
        .unwrap_or_default()
        .is_empty()
        || token_expiry <= now + 300
    {
        auth::refresh_token(config_path, config.clone())
            .await
            .context("Access token is missing or expires soon, and refresh failed")?;
        config = WxccConfig::load(&config_path.to_string_lossy())?;
    }
    let api = ApiClient::new(&config)?;

    tracing::info!("Fetching Webex Contact Center sites, teams, skill profiles, users, and queues");
    let sites = api.list("v2/site").await?;
    let teams = api.list("v2/team").await?;
    let profiles = api.list("v2/skill-profile").await?;
    let users = api.list("v2/user").await?;
    let queues = api.list("v2/contact-service-queue").await?;

    let site_names: HashMap<String, String> = sites
        .iter()
        .map(|site| (id_at(site), display_name(site)))
        .filter(|(id, _)| !id.is_empty())
        .collect();
    let team_names: HashMap<String, String> = teams
        .iter()
        .map(|team| (id_at(team), display_name(team)))
        .filter(|(id, _)| !id.is_empty())
        .collect();
    let profile_names: HashMap<String, String> = profiles
        .iter()
        .map(|profile| (id_at(profile), display_name(profile)))
        .filter(|(id, _)| !id.is_empty())
        .collect();

    let mut members = HashMap::new();
    let mut member_by_ci_id = HashMap::new();
    let mut user_details = HashMap::new();
    let mut user_detail_errors = HashMap::new();
    for user in &users {
        let ci_id = text_at(user, &["ciUserId", "ciUserID"]);
        let user_id = id_at(user);
        let detail = if user_id.is_empty() {
            None
        } else {
            match api
                .get(&format!("v2/user/{}", urlencoding::encode(&user_id)))
                .await
            {
                Ok(detail) => {
                    user_details.insert(user_id.clone(), detail.clone());
                    Some(detail)
                }
                Err(error) => {
                    let message = format!("{error:#}");
                    tracing::warn!(user_id, error = %message, "Could not retrieve full user details; exporting list response and recording the failure");
                    user_detail_errors.insert(user_id.clone(), message);
                    None
                }
            }
        };
        let member = merge_member_details(user, detail.as_ref(), &site_names, &profile_names);
        let id = member.id.clone();
        if !id.is_empty() {
            members.insert(id.clone(), member);
        }
        if !ci_id.is_empty() && !id.is_empty() {
            member_by_ci_id.insert(ci_id, id);
        }
    }

    // Fetch profile details because List APIs intentionally omit nested skill arrays.
    let profile_ids: HashSet<String> = members
        .values()
        .map(|member| member.skill_profile_id.clone())
        .filter(|id| !id.is_empty())
        .collect();
    let mut profile_skills = HashMap::new();
    for profile_id in profile_ids {
        match api
            .get(&format!(
                "skill-profile/{}",
                urlencoding::encode(&profile_id)
            ))
            .await
        {
            Ok(detail) => {
                let name = display_name(&detail);
                let skills = skill_set(&detail);
                if !name.is_empty() || !skills.is_empty() {
                    profile_skills.insert(profile_id, (name, skills));
                }
            }
            Err(error) => tracing::warn!("Could not retrieve skill profile details: {error:#}"),
        }
    }
    for member in members.values_mut() {
        if let Some((name, skills)) = profile_skills.get(&member.skill_profile_id) {
            if member.skill_profile_name.is_empty() {
                member.skill_profile_name = name.clone();
            }
            if member.skills.is_empty() {
                member.skills = skills.clone();
            }
        }
    }

    // Retrieve complete queue resources because List responses no longer include relationship arrays.
    let mut full_queues = Vec::with_capacity(queues.len());
    for queue in &queues {
        let id = id_at(queue);
        if id.is_empty() {
            continue;
        }
        let detail = api
            .get(&format!(
                "v2/contact-service-queue/{}",
                urlencoding::encode(&id)
            ))
            .await
            .with_context(|| format!("Failed to retrieve complete details for queue {id}"))?;
        full_queues.push(detail);
    }

    // Team membership is read from the full Team resource, not the reduced List response.
    let mut team_members: HashMap<String, HashSet<String>> = HashMap::new();
    for team in &teams {
        let id = id_at(team);
        if id.is_empty() {
            continue;
        }
        let detail = api
            .get_optional(&format!("v2/team/{}", urlencoding::encode(&id)))
            .await
            .with_context(|| format!("Failed to retrieve team details for {id}"))?;
        if detail.is_none() {
            tracing::warn!(
                "Team {id} returned HTTP 404 for its detail endpoint; using membership data from the Team list response"
            );
        }
        let ids = team_member_ids(detail.as_ref(), team);
        let mapped = ids
            .into_iter()
            .map(|member_id| {
                member_by_ci_id
                    .get(&member_id)
                    .cloned()
                    .unwrap_or(member_id)
            })
            .filter(|member_id| members.contains_key(member_id))
            .collect();
        team_members.insert(id, mapped);
    }

    // Use Cisco's per-user skill-queue mapping rather than duplicating its skill eligibility rules.
    for user in &users {
        let user_id = text_at(user, &["id", "userId", "ciUserId"]);
        let Some(member_id) = member_by_ci_id
            .get(&text_at(user, &["ciUserId", "ciUserID"]))
            .cloned()
            .or_else(|| members.contains_key(&user_id).then_some(user_id))
        else {
            continue;
        };
        let path = format!(
            "v2/contact-service-queue/by-user-id/{}/skill-based-queues",
            urlencoding::encode(
                &text_at(user, &["id", "userId"])
                    .or_else_empty(|| text_at(user, &["ciUserId", "ciUserID"]))
            )
        );
        match api.list(&path).await {
            Ok(skill_queues) => {
                if let Some(member) = members.get_mut(&member_id) {
                    for queue in skill_queues {
                        let queue_id = id_at(&queue);
                        if !queue_id.is_empty() {
                            member.skill_queue_ids.insert(queue_id);
                        }
                    }
                }
            }
            Err(error) => {
                tracing::warn!("Could not retrieve skill-based queue mapping for a user: {error:#}")
            }
        }
    }

    let mut queue_rows = Vec::with_capacity(full_queues.len());
    for queue in full_queues {
        let id = id_at(&queue);
        let mut member_ids = HashSet::new();
        for agent in array_at(&queue, &["agents", "users", "members"]) {
            let agent_id = id_at(agent);
            if members.contains_key(&agent_id) {
                member_ids.insert(agent_id);
            } else {
                let ci_id = text_at(agent, &["ciUserId", "ciUserID"]);
                if let Some(mapped) = member_by_ci_id.get(&ci_id) {
                    member_ids.insert(mapped.clone());
                }
            }
        }
        for team_id in queue_team_ids(&queue) {
            if let Some(ids) = team_members.get(&team_id) {
                member_ids.extend(ids.iter().cloned());
            }
        }
        for member in members.values() {
            if member.skill_queue_ids.contains(&id) {
                member_ids.insert(member.id.clone());
            }
        }
        let site_id = text_at(&queue, &["siteId", "siteID"]);
        let site_name = text_at(&queue, &["siteName"])
            .or_else_empty(|| site_names.get(&site_id).cloned().unwrap_or_default());
        queue_rows.push(Queue {
            id,
            name: display_name(&queue),
            queue_type: text_at(&queue, &["queueType", "type"]),
            site_id,
            site_name,
            member_ids,
        });
    }

    let (csv_bytes, row_count) = build_csv(&queue_rows, &members, &site_names)?;
    write_csv_with_bom(output_path, &csv_bytes).await?;

    let users_path = users_output_path(output_path);
    let (users_csv, users_exported) = build_users_csv(
        &users,
        &user_details,
        &user_detail_errors,
        &members,
        &team_members,
        &team_names,
        &queue_rows,
    )?;
    write_csv_with_bom(&users_path, &users_csv).await?;

    tracing::info!(
        "Collected {} sites, {} queues, {} users; exported {} queue relationship rows to {} and {} user records to {} ({} teams; {} user detail failures)",
        sites.len(), queues.len(), users.len(), row_count, output_path.display(),
        users_exported, users_path.display(), team_names.len(), user_detail_errors.len()
    );
    Ok(row_count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn user_csv_preserves_all_dynamic_fields_and_records_detail_failures() {
        let users = vec![
            json!({"id":"user-1","email":"agent@example.com","customListField":{"enabled":true},"listArray":["a","b"]}),
            json!({"id":"user-2","status":"active"}),
        ];
        let details = HashMap::from([(
            "user-1".to_string(),
            json!({"customDetailField":42,"nested":{"department":"Support"},"listArray":["detail-value"]}),
        )]);
        let errors = HashMap::from([("user-2".to_string(), "HTTP 503".to_string())]);
        let (bytes, count) = build_users_csv(
            &users,
            &details,
            &errors,
            &HashMap::new(),
            &HashMap::new(),
            &HashMap::new(),
            &[],
        )
        .unwrap();
        let mut reader = csv::ReaderBuilder::new().from_reader(bytes.as_slice());
        let headers = reader.headers().unwrap().clone();
        let records = reader
            .records()
            .collect::<std::result::Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(count, 2);
        assert!(headers.iter().any(|h| h == "list.customListField.enabled"));
        assert!(headers.iter().any(|h| h == "detail.customDetailField"));
        assert!(headers.iter().any(|h| h == "user.nested.department"));
        assert!(headers.iter().any(|h| h == "collection.raw_list_json"));
        assert!(headers.iter().any(|h| h == "collection.raw_detail_json"));
        let detail_col = headers
            .iter()
            .position(|h| h == "detail.customDetailField")
            .unwrap();
        assert_eq!(records[0].get(detail_col), Some("42"));
        let status_col = headers
            .iter()
            .position(|h| h == "collection.detail_status")
            .unwrap();
        assert_eq!(records[1].get(status_col), Some("failed"));
        let error_col = headers
            .iter()
            .position(|h| h == "collection.detail_error")
            .unwrap();
        assert_eq!(records[1].get(error_col), Some("HTTP 503"));
    }

    #[test]
    fn nested_json_merge_keeps_fields_from_both_user_responses() {
        let merged = merge_json_objects(
            &json!({"name":"Agent","nested":{"fromList":true}}),
            &json!({"name":"Full Agent","nested":{"fromDetail":true}}),
        );
        assert_eq!(merged["name"], "Full Agent");
        assert_eq!(merged["nested"]["fromList"], true);
        assert_eq!(merged["nested"]["fromDetail"], true);
    }

    #[test]
    fn users_output_path_does_not_overwrite_the_primary_export() {
        assert_eq!(
            users_output_path(Path::new("exports/wxcc_data.csv")),
            Path::new("exports/wxcc_users.csv")
        );
        assert_eq!(
            users_output_path(Path::new("exports/wxcc_users.csv")),
            Path::new("exports/wxcc_users_details.csv")
        );
    }

    #[test]
    fn rate_limit_retry_delay_prefers_retry_after_seconds() {
        assert_eq!(
            rate_limit_retry_delay(Some("7"), 0),
            std::time::Duration::from_secs(7)
        );
    }

    #[test]
    fn rate_limit_retry_delay_uses_exponential_backoff_without_retry_after() {
        assert_eq!(
            rate_limit_retry_delay(None, 0),
            std::time::Duration::from_secs(1)
        );
        assert_eq!(
            rate_limit_retry_delay(None, 1),
            std::time::Duration::from_secs(2)
        );
        assert_eq!(
            rate_limit_retry_delay(None, 4),
            std::time::Duration::from_secs(16)
        );
    }

    #[test]
    fn skill_profile_get_by_id_uses_unversioned_documented_endpoint() {
        let api = ApiClient {
            client: reqwest::Client::new(),
            base_url: "https://api.wxcc-us1.cisco.com".into(),
            org_id: "org-1".into(),
            access_token: "token".into(),
        };
        assert_eq!(
            api.endpoint("skill-profile/profile-1").unwrap(),
            "https://api.wxcc-us1.cisco.com/organization/org-1/skill-profile/profile-1"
        );
        assert_eq!(
            api.endpoint("v2/skill-profile").unwrap(),
            "https://api.wxcc-us1.cisco.com/organization/org-1/v2/skill-profile"
        );
        assert!(api.endpoint("v1/skill-profile/profile-1").is_err());
        assert!(api.endpoint("skill-profile").is_err());
        assert!(api.endpoint("skill-profile/profile-1/extra").is_err());
    }

    #[test]
    fn supported_wxcc_user_and_profile_detail_paths_are_allowed() {
        let api = ApiClient {
            client: reqwest::Client::new(),
            base_url: "https://api.wxcc-us1.cisco.com".into(),
            org_id: "org-1".into(),
            access_token: "token".into(),
        };
        for path in [
            "user/user-1",
            "agent-profile/agent-profile-1",
            "multimedia-profile/multimedia-profile-1",
            "skill-profile/skill-profile-1",
            "v2/agent-profile",
            "v2/multimedia-profile",
        ] {
            assert!(api.endpoint(path).is_ok(), "expected {path} to be allowed");
        }
        assert!(api.endpoint("user/user-1/extra").is_err());
        assert!(api.endpoint("user/").is_err());
    }

    #[test]
    fn skill_profile_list_remains_v2_only() {
        let api = ApiClient {
            client: reqwest::Client::new(),
            base_url: "https://api.wxcc-us1.cisco.com".into(),
            org_id: "org-1".into(),
            access_token: "token".into(),
        };
        assert!(api.endpoint("v2/skill-profile").is_ok());
        assert!(api.endpoint("skill-profile/profile-1").is_ok());
    }

    #[test]
    fn list_response_supports_array_and_envelope_shapes() {
        assert_eq!(response_items(json!([{"id":"1"}])).unwrap().len(), 1);
        assert_eq!(
            response_items(json!({"data":[{"id":"1"}]})).unwrap().len(),
            1
        );
        assert_eq!(
            response_items(json!({"items":[{"id":"1"}]})).unwrap().len(),
            1
        );
        assert_eq!(response_resource(json!({"data":{"id":"1"}}))["id"], "1");
        assert!(response_items(json!({"error":"bad"})).is_none());
    }

    #[test]
    fn team_membership_falls_back_to_list_data_when_detail_is_missing() {
        let summary = json!({
            "userIds": ["user-a"],
            "users": [{"id": "user-b"}, {"id": "user-a"}],
            "members": ["user-c", "user-b"]
        });
        let ids = team_member_ids(None, &summary);
        assert_eq!(ids, vec!["user-a", "user-b", "user-c"]);
    }

    #[test]
    fn team_membership_merges_detail_and_list_data_without_losing_members() {
        let detail = json!({"userIds": ["user-a", "user-b"]});
        let summary = json!({"userIds": ["user-b", "user-c"]});
        let ids = team_member_ids(Some(&detail), &summary);
        assert_eq!(ids, vec!["user-a", "user-b", "user-c"]);
    }

    #[test]
    fn queue_team_relationships_are_extracted_from_full_queue_resource() {
        let queue = json!({
            "callDistributionGroups": [
                {"teams":[{"id":"team-a"},{"teamId":"team-b"}]},
                {"teamId":"team-c"}
            ]
        });
        let mut ids = queue_team_ids(&queue);
        ids.sort();
        assert_eq!(ids, vec!["team-a", "team-b", "team-c"]);
    }

    #[test]
    fn empty_queue_is_exported_as_one_row_with_blank_member_fields() {
        let queue = Queue {
            id: "queue-1".into(),
            name: "Empty queue".into(),
            queue_type: "agentBased".into(),
            site_id: "site-1".into(),
            site_name: "Cairo".into(),
            member_ids: HashSet::new(),
        };
        let (csv_bytes, rows) = build_csv(&[queue], &HashMap::new(), &HashMap::new()).unwrap();
        let mut reader = csv::ReaderBuilder::new().from_reader(csv_bytes.as_slice());
        let records = reader
            .records()
            .collect::<std::result::Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(rows, 1);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].get(2), Some("queue-1"));
        assert!(records[0].iter().skip(5).all(str::is_empty));
    }

    #[test]
    fn skill_sets_are_serialized_in_one_delimited_column() {
        let user = json!({
            "skills": [
                {"skillName":"English","proficiencyValue":10,"skillType":"proficiency"}
            ],
            "activeSkills": [
                {"skillName":"Arabic","booleanValue":true,"skillType":"boolean"}
            ],
            "activeEnumSkills": [
                {"enumSkillName":"Language","enumSkillValue":"English","skillType":"enum"}
            ]
        });
        assert_eq!(
            skill_set(&user),
            "English=10 [proficiency]; Arabic=true [boolean]; Language=English [enum]"
        );
    }

    #[test]
    fn timestamps_are_exported_as_utc_iso8601_when_epoch_millis() {
        let user = json!({"createdTime": 1_700_000_000_000i64});
        assert_eq!(
            date_value(&user, &["createdTime"]),
            "2023-11-14T22:13:20+00:00"
        );
    }
}

#[cfg(test)]
mod webex_scim_tests {
    use super::*;

    #[test]
    fn webex_full_name_is_split_according_to_handler_policy() {
        assert_eq!(
            split_webex_full_name("Mahmoud Ibrahim Hassan").unwrap(),
            ("Mahmoud Ibrahim".to_string(), "Hassan".to_string())
        );
        assert_eq!(
            split_webex_full_name("Mahmoud Ibrahim").unwrap(),
            ("Mahmoud Ibrahim".to_string(), String::new())
        );
        assert_eq!(
            split_webex_full_name("Mahmoud").unwrap(),
            ("Mahmoud".to_string(), String::new())
        );
    }

    #[test]
    fn webex_full_name_rejects_blank_input() {
        assert!(split_webex_full_name("  \t ").is_err());
    }

    #[test]
    fn webex_scim_base_uses_the_configured_organization_id() {
        assert_eq!(
            webex_scim_base("org-id-123"),
            "https://webexapis.com/identity/scim/org-id-123/v2/Users"
        );
    }
}

#[cfg(test)]
mod webex_license_assignment_tests {
    use super::*;

    #[test]
    fn webex_license_assignment_payload_uses_ids_and_add_operations() {
        let payload = build_webex_license_assignment_payload(
            "agent@example.com",
            "org-id",
            &["license-a".to_string(), "license-b".to_string()],
        )
        .unwrap();
        assert_eq!(payload["email"], "agent@example.com");
        assert_eq!(payload["orgId"], "org-id");
        assert_eq!(payload["licenses"][0]["id"], "license-a");
        assert_eq!(payload["licenses"][0]["operation"], "add");
        assert_eq!(payload["licenses"][1]["id"], "license-b");
    }

    #[test]
    fn webex_license_assignment_payload_rejects_duplicates() {
        assert!(build_webex_license_assignment_payload(
            "agent@example.com",
            "",
            &["license-a".to_string(), "license-a".to_string()],
        )
        .is_err());
    }

    #[test]
    fn webex_license_assignment_payload_requires_email_and_license_ids() {
        assert!(
            build_webex_license_assignment_payload("", "", &["license-a".to_string()]).is_err()
        );
        assert!(build_webex_license_assignment_payload("agent@example.com", "", &[]).is_err());
    }
}

#[cfg(test)]
mod wxcc_user_update_tests {
    use super::*;

    #[test]
    fn webex_next_page_parser_accepts_only_official_https_host() {
        assert_eq!(
            next_webex_page("<https://webexapis.com/v1/locations?max=100&after=abc>; rel=\"next\""),
            Some("https://webexapis.com/v1/locations?max=100&after=abc".to_string())
        );
        assert!(next_webex_page("<https://attacker.example/v1/locations>; rel=\"next\"").is_none());
        assert!(next_webex_page("<http://webexapis.com/v1/locations>; rel=\"next\"").is_none());
        assert!(next_webex_page("<https://webexapis.com/v1/locations>; rel=\"prev\"").is_none());
    }

    #[test]
    fn wxcc_user_update_preserves_unselected_resource_fields() {
        let mut user = serde_json::json!({
            "id": "user-1",
            "email": "agent@example.com",
            "siteId": "old-site",
            "teamIds": ["old-team"],
            "agentCapabilitiesEnabled": true,
            "agentProfileId": "profile-1",
            "customField": "keep-me"
        });
        let payload = serde_json::json!({
            "user_id": "user-1",
            "site_id": "new-site"
        });
        apply_wxcc_user_update(&mut user, &payload).unwrap();
        assert_eq!(user["siteId"], "new-site");
        assert_eq!(user["teamIds"][0], "old-team");
        assert_eq!(user["customField"], "keep-me");
        assert_eq!(user["email"], "agent@example.com");
    }

    #[test]
    fn wxcc_user_update_rejects_contact_center_without_capabilities() {
        let mut user = serde_json::json!({
            "contactCenterEnabled": false,
            "agentCapabilitiesEnabled": false,
            "supervisorCapabilitiesEnabled": false
        });
        let payload = serde_json::json!({
            "user_id": "user-1",
            "contact_center_enabled": true
        });
        assert!(apply_wxcc_user_update(&mut user, &payload).is_err());
    }

    #[test]
    fn wxcc_user_update_accepts_contact_center_with_agent_capability() {
        let mut user = serde_json::json!({
            "contactCenterEnabled": false,
            "agentCapabilitiesEnabled": false,
            "supervisorCapabilitiesEnabled": false,
            "siteId": "site-1",
            "teamIds": ["team-1"],
            "agentProfileId": "profile-1"
        });
        let payload = serde_json::json!({
            "user_id": "user-1",
            "contact_center_enabled": true,
            "agent_capabilities_enabled": true
        });
        apply_wxcc_user_update(&mut user, &payload).unwrap();
        assert_eq!(user["contactCenterEnabled"], true);
        assert_eq!(user["agentCapabilitiesEnabled"], true);
    }

    #[test]
    fn wxcc_agent_capabilities_require_site_team_and_agent_profile() {
        for (field, value) in [
            ("siteId", serde_json::Value::Null),
            ("teamIds", serde_json::json!([])),
            ("agentProfileId", serde_json::Value::Null),
        ] {
            let mut user = serde_json::json!({
                "siteId": "site-1",
                "teamIds": ["team-1"],
                "agentProfileId": "profile-1",
                "agentCapabilitiesEnabled": false
            });
            user[field] = value;
            let payload = serde_json::json!({
                "user_id": "user-1",
                "agent_capabilities_enabled": true
            });
            let error = apply_wxcc_user_update(&mut user, &payload)
                .unwrap_err()
                .to_string();
            assert!(error.contains(match field {
                "siteId" => "requires a Site",
                "teamIds" => "requires at least one Team",
                _ => "requires an Agent Profile",
            }));
        }
    }

    #[test]
    fn wxcc_user_update_preserves_existing_team_ids_when_team_ids_are_omitted() {
        let mut user = serde_json::json!({
            "siteId": "site-1",
            "teamIds": ["team-1"],
            "agentProfileId": "profile-1",
            "agentCapabilitiesEnabled": true
        });
        let payload = serde_json::json!({
            "user_id": "user-1",
            "agent_profile_id": "profile-2"
        });
        apply_wxcc_user_update(&mut user, &payload).unwrap();
        assert_eq!(user["teamIds"], serde_json::json!(["team-1"]));
    }

    #[test]
    fn wxcc_user_active_can_be_suspended_without_disabling_contact_center() {
        let mut user = serde_json::json!({
            "id": "user-1",
            "active": true,
            "contactCenterEnabled": true,
            "agentCapabilitiesEnabled": true,
            "supervisorCapabilitiesEnabled": false,
            "siteId": "site-1",
            "teamIds": ["team-1"],
            "agentProfileId": "profile-1"
        });
        let payload = serde_json::json!({
            "user_id": "user-1",
            "active": false
        });
        apply_wxcc_user_update(&mut user, &payload).unwrap();
        assert_eq!(user["active"], false);
        assert_eq!(user["contactCenterEnabled"], true);
        assert_eq!(user["agentCapabilitiesEnabled"], true);
    }

    #[test]
    fn wxcc_user_active_requires_boolean() {
        let mut user = serde_json::json!({"active": true});
        let payload = serde_json::json!({"user_id": "user-1", "active": "inactive"});
        assert!(apply_wxcc_user_update(&mut user, &payload).is_err());
    }

    #[test]
    fn wxcc_user_update_rejects_unknown_fields() {
        let mut user = serde_json::json!({"id": "user-1"});
        let payload = serde_json::json!({
            "user_id": "user-1",
            "password": "not-allowed"
        });
        assert!(apply_wxcc_user_update(&mut user, &payload).is_err());
    }
}


#[cfg(test)]
mod pagination_http_integration_tests {
    use super::ApiClient;
    use serde_json::{json, Value};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    };
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    async fn mock_server(
        expected_requests: usize,
        fail_page: Option<usize>,
        rate_limit_page_once: Option<usize>,
    ) -> (String, tokio::task::JoinHandle<()>, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let seen_rate_limit = Arc::new(Mutex::new(false));
        let active = Arc::new(AtomicUsize::new(0));
        let max_active = Arc::new(AtomicUsize::new(0));
        let server_seen = Arc::clone(&seen_rate_limit);
        let server_active = Arc::clone(&active);
        let server_max_active = Arc::clone(&max_active);

        let task = tokio::spawn(async move {
            let mut workers = tokio::task::JoinSet::new();
            for _ in 0..expected_requests {
                let (mut stream, _) = listener.accept().await.unwrap();
                let seen = Arc::clone(&server_seen);
                let active = Arc::clone(&server_active);
                let max_active = Arc::clone(&server_max_active);
                workers.spawn(async move {
                    let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                    max_active.fetch_max(current, Ordering::SeqCst);
                    let mut request = Vec::new();
                    let mut chunk = [0u8; 1024];
                    loop {
                        let count = stream.read(&mut chunk).await.unwrap();
                        if count == 0 {
                            break;
                        }
                        request.extend_from_slice(&chunk[..count]);
                        if request.windows(4).any(|window| window == b"\r\n\r\n") {
                            break;
                        }
                    }
                    let request = String::from_utf8_lossy(&request);
                    let page = request
                        .lines()
                        .next()
                        .and_then(|line| line.split_whitespace().nth(1))
                        .and_then(|target| target.split("page=").nth(1))
                        .and_then(|value| value.split('&').next())
                        .and_then(|value| value.parse::<usize>().ok())
                        .unwrap_or(0);

                    let rate_limited = if rate_limit_page_once == Some(page) {
                        let mut seen = seen.lock().unwrap();
                        if !*seen {
                            *seen = true;
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    };
                    let status = if rate_limited {
                        429
                    } else if fail_page == Some(page) {
                        500
                    } else {
                        200
                    };
                    let body = if status == 200 {
                        let count = if page == 2 { 50 } else { 100 };
                        let items = (0..count)
                            .map(|index| json!({"id": format!("{}-{}", page, index)}))
                            .collect::<Vec<Value>>();
                        json!({
                            "meta": {"totalPages": 3, "totalRecords": 250},
                            "data": items
                        })
                        .to_string()
                    } else {
                        json!({"error": "mock failure"}).to_string()
                    };
                    let reason = match status {
                        200 => "OK",
                        429 => "Too Many Requests",
                        _ => "Internal Server Error",
                    };
                    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                    let response = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nRetry-After: 0\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(response.as_bytes()).await;
                    let _ = stream.shutdown().await;
                    active.fetch_sub(1, Ordering::SeqCst);
                });
            }
            while workers.join_next().await.is_some() {}
        });

        (
            format!("http://{address}"),
            task,
            max_active,
        )
    }

    fn client(base_url: String) -> ApiClient {
        ApiClient {
            client: reqwest::Client::new(),
            base_url,
            org_id: "test-org".to_string(),
            access_token: "test-token".to_string(),
        }
    }

    #[tokio::test]
    async fn concurrently_fetches_all_pages_and_retries_a_rate_limited_page() {
        let (base_url, server, max_active) = mock_server(4, None, Some(1)).await;
        let records = client(base_url).list("v2/users").await.unwrap();
        server.await.unwrap();

        assert_eq!(records.len(), 250);
        assert_eq!(records[0]["id"], "0-0");
        assert_eq!(records[100]["id"], "1-0");
        assert_eq!(records[249]["id"], "2-49");
        assert!(max_active.load(Ordering::SeqCst) >= 2);
    }

    #[tokio::test]
    async fn fails_closed_when_any_advertised_page_returns_server_error() {
        let (base_url, server, _) = mock_server(3, Some(2), None).await;
        let result = client(base_url).list("v2/users").await;
        server.await.unwrap();

        assert!(result.is_err());
        assert!(format!("{:#}", result.unwrap_err()).contains("HTTP 500"));
    }
}
