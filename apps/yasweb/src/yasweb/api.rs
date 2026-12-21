use aes::cipher::{BlockCipherEncrypt, KeyInit};
use aes::Aes128;
use anyhow::{bail, Context, Result};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use jiff::{
    civil::{Date, DateTime},
    tz::TimeZone,
    Timestamp, ZonedDateTime,
};
use reqwest::{header::HeaderMap, Method, StatusCode, Url};
use ring::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_FIXED};
use rust_xlsxwriter::{Color, Format, FormatAlign, Workbook};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;
use tracing::{info, trace, warn};

use crate::yasweb::config::{DiscoveredReportFilters, FilterSettings, YaswebConfig};
use crate::yasweb::diagnostics::{format_body, redact_headers, redact_url};

const AUTH_PORT: u16 = 8036;
const MIS_PORT: u16 = 8078;
const AUTH_MACHINE_NAME: &str = "YARWEB_UI";
const AES_KEY: &[u8; 16] = b"+y.a.s.a.i.i+yar";
const MAX_SAFE_EXCEL_INTEGER: u64 = 9_007_199_254_740_991;
static API_REQUEST_SEQUENCE: AtomicU64 = AtomicU64::new(1);

async fn log_yasweb_http_exchange(event: Value) {
    let _ = tokio::task::spawn_blocking(move || {
        crm_tool::http_diagnostics::write_http_exchange_log("yasweb", event)
    })
    .await
    .map_err(|error| tracing::error!(%error, "YASWEB API diagnostics task failed"))
    .and_then(|result| {
        result.map_err(|error| tracing::error!(%error, "YASWEB API diagnostics write failed"))
    });
}

#[derive(Debug, Clone)]
struct ApiEndpoints {
    portal: Url,
    auth: Url,
    mis: Url,
}

fn derive_endpoints(portal_url: &str) -> Result<ApiEndpoints> {
    let mut portal = Url::parse(portal_url.trim())
        .with_context(|| format!("Invalid Yasweb portal URL: {}", portal_url))?;
    if !matches!(portal.scheme(), "http" | "https") {
        bail!("Yasweb API mode requires an HTTP or HTTPS portal URL");
    }
    portal.set_path("/");
    portal.set_query(None);
    portal.set_fragment(None);

    let mut auth = portal.clone();
    auth.set_port(Some(AUTH_PORT))
        .map_err(|_| anyhow::anyhow!("Could not set Yasweb authentication API port"))?;
    auth.set_path("/api/v1");

    let mut mis = portal.clone();
    mis.set_port(Some(MIS_PORT))
        .map_err(|_| anyhow::anyhow!("Could not set Yasweb MIS API port"))?;
    mis.set_path("/api/v1");

    Ok(ApiEndpoints { portal, auth, mis })
}

fn api_url(base: &Url, relative_path: &str) -> Result<Url> {
    let mut url = base.clone();
    let path = format!(
        "{}/{}",
        base.path().trim_end_matches('/'),
        relative_path.trim_start_matches('/')
    );
    url.set_path(&path);
    Ok(url)
}

fn encrypt_signin_payload(payload: &Value) -> Result<String> {
    let plaintext =
        serde_json::to_vec(payload).context("Could not serialize Yasweb login payload")?;
    let cipher = Aes128::new_from_slice(AES_KEY)
        .map_err(|_| anyhow::anyhow!("Invalid Yasweb login encryption key"))?;

    let padding_len = 16 - (plaintext.len() % 16);
    let mut padded = plaintext;
    padded.extend(std::iter::repeat_n(padding_len as u8, padding_len));

    let mut previous_block = *AES_KEY;
    for chunk in padded.as_chunks_mut::<16>().0 {
        for (byte, previous) in chunk.iter_mut().zip(previous_block.iter()) {
            *byte ^= previous;
        }
        let mut block = aes::cipher::Block::<Aes128>::default();
        block.copy_from_slice(chunk);
        cipher.encrypt_block(&mut block);
        chunk.copy_from_slice(&block);
        previous_block.copy_from_slice(chunk);
    }

    Ok(BASE64.encode(padded))
}

fn read_der_length(bytes: &[u8], cursor: &mut usize) -> Result<usize> {
    let first = *bytes
        .get(*cursor)
        .context("Malformed Yasweb public key: missing DER length")?;
    *cursor += 1;
    if first & 0x80 == 0 {
        return Ok(first as usize);
    }

    let length_bytes = (first & 0x7f) as usize;
    if length_bytes == 0 || length_bytes > std::mem::size_of::<usize>() {
        bail!("Malformed Yasweb public key: unsupported DER length");
    }
    let mut length = 0usize;
    for _ in 0..length_bytes {
        let byte = *bytes
            .get(*cursor)
            .context("Malformed Yasweb public key: truncated DER length")?;
        *cursor += 1;
        length = length
            .checked_mul(256)
            .and_then(|value| value.checked_add(byte as usize))
            .context("Malformed Yasweb public key: DER length overflow")?;
    }
    Ok(length)
}

fn read_der_value<'a>(bytes: &'a [u8], cursor: &mut usize, expected_tag: u8) -> Result<&'a [u8]> {
    let tag = *bytes
        .get(*cursor)
        .context("Malformed Yasweb public key: missing DER tag")?;
    if tag != expected_tag {
        bail!("Malformed Yasweb public key: unexpected DER tag");
    }
    *cursor += 1;
    let length = read_der_length(bytes, cursor)?;
    let end = (*cursor)
        .checked_add(length)
        .context("Malformed Yasweb public key: DER offset overflow")?;
    let value = bytes
        .get(*cursor..end)
        .context("Malformed Yasweb public key: truncated DER value")?;
    *cursor = end;
    Ok(value)
}

fn extract_p256_public_point(spki_der: &[u8]) -> Result<Vec<u8>> {
    let mut outer_cursor = 0;
    let sequence = read_der_value(spki_der, &mut outer_cursor, 0x30)?;
    let mut sequence_cursor = 0;
    let _algorithm = read_der_value(sequence, &mut sequence_cursor, 0x30)?;
    let bit_string = read_der_value(sequence, &mut sequence_cursor, 0x03)?;
    if bit_string.len() != 66 || bit_string[0] != 0 || bit_string[1] != 0x04 {
        bail!("Yasweb public key is not an uncompressed P-256 SPKI key");
    }
    Ok(bit_string[1..].to_vec())
}

fn verify_es256_response(public_key_der: &[u8], body: &[u8], signature_b64: &str) -> Result<()> {
    let public_point = extract_p256_public_point(public_key_der)?;
    let signature = BASE64
        .decode(signature_b64)
        .context("Yasweb response signature is not valid Base64")?;
    if signature.len() != 64 {
        bail!("Yasweb ES256 response signature has an unexpected length");
    }
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, public_point)
        .verify(body, &signature)
        .map_err(|_| anyhow::anyhow!("Yasweb login response signature verification failed"))
}

#[derive(Clone)]
struct ApiSession {
    employee_id: String,
    site_name: String,
    hospital_id: i64,
    access_token: String,
    generation: u64,
}

struct ApiHttpResponse {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

pub struct ApiClient {
    http: reqwest::Client,
    endpoints: ApiEndpoints,
    tenant_id: String,
    employee_id: String,
    password: String,
    session: Mutex<ApiSession>,
    public_key: Mutex<Option<Vec<u8>>>,
}

#[derive(Debug, Clone)]
pub struct ApiReportResult {
    pub columns: Vec<Value>,
    pub rows: Vec<Value>,
    pub discovered_filters: DiscoveredReportFilters,
    pub hospital_name: String,
    pub report_name: String,
    pub date_range: String,
    pub employee_id: String,
}

impl ApiClient {
    pub async fn connect(config: &YaswebConfig) -> Result<Self> {
        let password = config
            .password
            .as_deref()
            .filter(|value| !value.is_empty())
            .context("Yasweb API mode requires a non-empty password in yasweb_config.json")?
            .to_string();
        if config.username.trim().is_empty() {
            bail!("Yasweb API mode requires username to contain the employee ID");
        }

        let endpoints = derive_endpoints(&config.url)?;
        let timeout_seconds = config.timeout_minutes.saturating_mul(60).max(30);
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(timeout_seconds))
            .build()
            .context("Could not create Yasweb API HTTP client")?;

        let settings_url = endpoints
            .portal
            .join("configuration/app-settings.config.json")
            .context("Could not build Yasweb app-settings URL")?;
        let settings_request_id = API_REQUEST_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let settings_started = Instant::now();
        trace!(
            target: "yasweb::http",
            request_id = settings_request_id,
            event = "settings_request_started",
            timestamp = %ZonedDateTime::now().strftime("%Y-%m-%dT%H:%M:%S%.3f%:z").to_string(),
            method = "GET",
            url = %redact_url(&settings_url),
            "YASWEB SETTINGS REQUEST"
        );
        let settings_response = http
            .get(settings_url.clone())
            .send()
            .await
            .context("Could not load Yasweb app-settings configuration")?;
        let settings_status = settings_response.status();
        let settings_headers = serde_json::to_string(&redact_headers(settings_response.headers()))
            .unwrap_or_else(|_| "{}".to_string());
        let settings_body = settings_response
            .bytes()
            .await
            .context("Could not read Yasweb app-settings response body")?
            .to_vec();
        trace!(
            target: "yasweb::http",
            request_id = settings_request_id,
            event = "settings_response_received",
            timestamp = %ZonedDateTime::now().strftime("%Y-%m-%dT%H:%M:%S%.3f%:z").to_string(),
            status = %settings_status,
            elapsed_ms = settings_started.elapsed().as_millis() as u64,
            headers = %settings_headers,
            body = %format_body(&settings_body, false),
            "YASWEB SETTINGS RESPONSE"
        );
        log_yasweb_http_exchange(serde_json::json!({
            "event": "http_exchange",
            "request_id": settings_request_id,
            "method": "GET",
            "endpoint": "/configuration/app-settings.config.json",
            "status": settings_status.as_u16(),
            "duration_ms": settings_started.elapsed().as_millis(),
            "request_body": null,
            "response_body": serde_json::from_slice::<Value>(&settings_body).ok(),
            "response_bytes": settings_body.len(),
            "outcome": if settings_status.is_success() { "success" } else { "http_error" }
        }))
        .await;
        if !settings_status.is_success() {
            bail!(
                "Yasweb app-settings request failed with HTTP {}",
                settings_status
            );
        }
        let settings: Value = serde_json::from_slice(&settings_body)
            .context("Yasweb app-settings response was not valid JSON")?;
        let tenant_id = settings
            .get("TENANT_ID")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .context("Yasweb app-settings did not contain TENANT_ID")?
            .to_string();

        let client = Self {
            http,
            endpoints,
            tenant_id,
            employee_id: config.username.trim().to_string(),
            password,
            session: Mutex::new(ApiSession {
                employee_id: String::new(),
                site_name: String::new(),
                hospital_id: 0,
                access_token: String::new(),
                generation: 0,
            }),
            public_key: Mutex::new(None),
        };
        let session = client.login_inner().await?;
        *client.session.lock().await = session;
        info!("YASWEB API authentication completed successfully");
        Ok(client)
    }

    async fn request_once(
        &self,
        method: Method,
        url: Url,
        payload: Option<Value>,
        encrypted_body: bool,
        auth_request: bool,
        access_token: Option<&str>,
    ) -> Result<ApiHttpResponse> {
        let request_id = API_REQUEST_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let mut request_builder = self
            .http
            .request(method, url)
            .header(reqwest::header::ACCEPT, "application/json, text/plain, */*")
            .header(
                "origin",
                self.endpoints.portal.origin().ascii_serialization(),
            )
            .header("referer", self.endpoints.portal.as_str())
            .header("x-tenant-id", &self.tenant_id);
        if auth_request {
            request_builder = request_builder.header("machinename", AUTH_MACHINE_NAME);
        }
        if let Some(access_token) = access_token {
            request_builder = request_builder.bearer_auth(access_token);
        }

        let mut request_payload_for_log = None;
        if let Some(payload) = payload {
            request_payload_for_log = Some(payload.clone());
            let safe_payload =
                serde_json::to_string_pretty(&crate::yasweb::diagnostics::redact_json(&payload))
                    .unwrap_or_else(|_| "[REQUEST PAYLOAD COULD NOT BE FORMATTED]".to_string());
            trace!(
                target: "yasweb::http",
                request_id,
                event = "request_payload_prepared",
                encrypted_body,
                payload = %safe_payload,
                "YASWEB HTTP REQUEST PAYLOAD"
            );
            if encrypted_body {
                let encrypted = encrypt_signin_payload(&payload)?;
                request_builder = request_builder
                    .header(reqwest::header::CONTENT_TYPE, "text/plain")
                    .body(encrypted);
            } else {
                request_builder = request_builder.json(&payload);
            }
        }

        let request = request_builder
            .build()
            .context("Could not build Yasweb API HTTP request")?;
        let request_started_at = ZonedDateTime::now()
            .strftime("%Y-%m-%dT%H:%M:%S%.3f%:z")
            .to_string();
        let request_started = Instant::now();
        let request_method = request.method().to_string();
        let request_endpoint = request.url().path().to_string();
        let request_headers = serde_json::to_string(&redact_headers(request.headers()))
            .unwrap_or_else(|_| "{}".to_string());
        let request_body = request
            .body()
            .and_then(reqwest::Body::as_bytes)
            .map(|body| format_body(body, encrypted_body))
            .unwrap_or_else(|| "[NO REQUEST BODY]".to_string());
        trace!(
            target: "yasweb::http",
            request_id,
            event = "request_started",
            timestamp = %request_started_at,
            endpoint = %request.url().path(),
            method = %request.method(),
            url = %redact_url(request.url()),
            headers = %request_headers,
            body = %request_body,
            "YASWEB HTTP REQUEST"
        );

        let response = match self.http.execute(request).await {
            Ok(response) => response,
            Err(error) => {
                let failed_at = ZonedDateTime::now()
                    .strftime("%Y-%m-%dT%H:%M:%S%.3f%:z")
                    .to_string();
                let error_text = format!("{error:#}");
                let safe_error = error
                    .url()
                    .map(|url| error_text.replace(url.as_str(), &redact_url(url)))
                    .unwrap_or(error_text);
                warn!(
                    target: "yasweb::http",
                    request_id,
                    event = "request_transport_error",
                    timestamp = %failed_at,
                    elapsed_ms = request_started.elapsed().as_millis() as u64,
                    error = %safe_error,
                    "YASWEB HTTP TRANSPORT FAILURE"
                );
                log_yasweb_http_exchange(serde_json::json!({
                    "event": "http_exchange",
                    "request_id": request_id,
                    "method": request_method,
                    "endpoint": request_endpoint,
                    "status": null,
                    "duration_ms": request_started.elapsed().as_millis(),
                    "request_body": request_payload_for_log,
                    "response_body": null,
                    "outcome": "transport_error",
                    "error": safe_error
                }))
                .await;
                return Err(error).context("Yasweb API HTTP request failed");
            }
        };
        let status = response.status();
        let headers = response.headers().clone();
        let response_headers =
            serde_json::to_string(&redact_headers(&headers)).unwrap_or_else(|_| "{}".to_string());
        let body = match response.bytes().await {
            Ok(body) => body.to_vec(),
            Err(error) => {
                let failed_at = ZonedDateTime::now()
                    .strftime("%Y-%m-%dT%H:%M:%S%.3f%:z")
                    .to_string();
                let error_text = format!("{error:#}");
                let safe_error = error
                    .url()
                    .map(|url| error_text.replace(url.as_str(), &redact_url(url)))
                    .unwrap_or(error_text);
                warn!(
                    target: "yasweb::http",
                    request_id,
                    event = "response_body_read_error",
                    timestamp = %failed_at,
                    status = %status,
                    elapsed_ms = request_started.elapsed().as_millis() as u64,
                    error = %safe_error,
                    "YASWEB HTTP RESPONSE BODY READ FAILURE"
                );
                log_yasweb_http_exchange(serde_json::json!({
                    "event": "http_exchange",
                    "request_id": request_id,
                    "method": request_method,
                    "endpoint": request_endpoint,
                    "status": status.as_u16(),
                    "duration_ms": request_started.elapsed().as_millis(),
                    "request_body": request_payload_for_log,
                    "response_body": null,
                    "outcome": "response_read_error",
                    "error": safe_error
                }))
                .await;
                return Err(error).context("Could not read Yasweb API response body");
            }
        };
        let response_body = format_body(&body, false);
        let response_completed_at = ZonedDateTime::now()
            .strftime("%Y-%m-%dT%H:%M:%S%.3f%:z")
            .to_string();
        trace!(
            target: "yasweb::http",
            request_id,
            event = "response_received",
            timestamp = %response_completed_at,
            status = %status,
            elapsed_ms = request_started.elapsed().as_millis() as u64,
            headers = %response_headers,
            body_bytes = body.len(),
            body = %response_body,
            "YASWEB HTTP RESPONSE"
        );
        log_yasweb_http_exchange(serde_json::json!({
            "event": "http_exchange",
            "request_id": request_id,
            "method": request_method,
            "endpoint": request_endpoint,
            "status": status.as_u16(),
            "duration_ms": request_started.elapsed().as_millis(),
            "request_body": request_payload_for_log,
            "response_body": serde_json::from_slice::<Value>(&body).ok(),
            "response_bytes": body.len(),
            "outcome": if status.is_success() { "success" } else { "http_error" }
        }))
        .await;
        Ok(ApiHttpResponse {
            status,
            headers,
            body,
        })
    }

    async fn public_key(&self) -> Result<Vec<u8>> {
        if let Some(key) = self.public_key.lock().await.clone() {
            return Ok(key);
        }

        let key_url = self
            .endpoints
            .portal
            .join("assets/security/public.key")
            .context("Could not build Yasweb response-signature public-key URL")?;
        let request_id = API_REQUEST_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let started = Instant::now();
        trace!(
            target: "yasweb::http",
            request_id,
            event = "public_key_request_started",
            timestamp = %ZonedDateTime::now().strftime("%Y-%m-%dT%H:%M:%S%.3f%:z").to_string(),
            method = "GET",
            url = %redact_url(&key_url),
            "YASWEB PUBLIC KEY REQUEST"
        );
        let response = self
            .http
            .get(key_url.clone())
            .send()
            .await
            .context("Could not download Yasweb response-signature public key")?;
        let status = response.status();
        let headers = serde_json::to_string(&redact_headers(response.headers()))
            .unwrap_or_else(|_| "{}".to_string());
        let key = response
            .bytes()
            .await
            .context("Could not read Yasweb response-signature public key")?
            .to_vec();
        trace!(
            target: "yasweb::http",
            request_id,
            event = "public_key_response_received",
            timestamp = %ZonedDateTime::now().strftime("%Y-%m-%dT%H:%M:%S%.3f%:z").to_string(),
            status = %status,
            elapsed_ms = started.elapsed().as_millis() as u64,
            headers = %headers,
            body_bytes = key.len(),
            body = %format_body(&key, false),
            "YASWEB PUBLIC KEY RESPONSE"
        );
        log_yasweb_http_exchange(serde_json::json!({
            "event": "http_exchange",
            "request_id": request_id,
            "method": "GET",
            "endpoint": "/assets/security/public.key",
            "status": status.as_u16(),
            "duration_ms": started.elapsed().as_millis(),
            "request_body": null,
            "response_body": null,
            "response_bytes": key.len(),
            "outcome": if status.is_success() { "success" } else { "http_error" }
        }))
        .await;
        if !status.is_success() {
            bail!("Yasweb public-key request failed with HTTP {}", status);
        }
        extract_p256_public_point(&key)?;

        let mut cached = self.public_key.lock().await;
        if cached.is_none() {
            *cached = Some(key.clone());
        }
        Ok(cached.clone().unwrap_or(key))
    }

    async fn response_data(&self, response: ApiHttpResponse, endpoint: &str) -> Result<Value> {
        if let Some(signature) = response
            .headers
            .get("x-response-signature")
            .and_then(|value| value.to_str().ok())
        {
            let algorithm = response
                .headers
                .get("x-signature-algorithm")
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default();
            if algorithm != "ES256" {
                bail!(
                    "Yasweb endpoint {} returned unsupported signature algorithm",
                    endpoint
                );
            }
            let key = self.public_key().await?;
            verify_es256_response(&key, &response.body, signature)?;
        }

        if !response.status.is_success() {
            warn!(
                target: "yasweb::http",
                event = "http_status_validation_failed",
                endpoint,
                status = %response.status,
                "YASWEB HTTP STATUS VALIDATION FAILED"
            );
            let message = serde_json::from_slice::<Value>(&response.body)
                .ok()
                .and_then(|value| {
                    value
                        .get("message")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .unwrap_or_else(|| "no response message".to_string());
            bail!(
                "Yasweb endpoint {} returned HTTP {}: {}",
                endpoint,
                response.status,
                message
            );
        }

        let envelope: Value = serde_json::from_slice(&response.body)
            .with_context(|| format!("Yasweb endpoint {} returned invalid JSON", endpoint))?;
        let api_status = envelope
            .get("status")
            .and_then(Value::as_i64)
            .unwrap_or(200);
        trace!(
            target: "yasweb::http",
            event = "api_envelope_validated",
            endpoint,
            api_status,
            data_present = envelope.get("data").is_some_and(|value| !value.is_null()),
            "YASWEB API ENVELOPE VALIDATION"
        );
        if api_status != 200 {
            warn!(
                target: "yasweb::http",
                event = "api_status_validation_failed",
                endpoint,
                api_status,
                "YASWEB API STATUS VALIDATION FAILED"
            );
            let message = envelope
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown API error");
            bail!(
                "Yasweb endpoint {} returned API status {}: {}",
                endpoint,
                api_status,
                message
            );
        }
        envelope
            .get("data")
            .filter(|value| !value.is_null())
            .cloned()
            .with_context(|| format!("Yasweb endpoint {} returned no data", endpoint))
    }

    fn is_auth_failure(response: &ApiHttpResponse) -> bool {
        if matches!(
            response.status,
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            return true;
        }
        serde_json::from_slice::<Value>(&response.body)
            .ok()
            .and_then(|value| value.get("status").and_then(Value::as_i64))
            .is_some_and(|status| {
                status == StatusCode::UNAUTHORIZED.as_u16() as i64
                    || status == StatusCode::FORBIDDEN.as_u16() as i64
            })
    }

    async fn request_api(
        &self,
        method: Method,
        url: Url,
        payload: Option<Value>,
        endpoint: &str,
    ) -> Result<Value> {
        let (generation, access_token) = {
            let session = self.session.lock().await;
            (session.generation, session.access_token.clone())
        };
        let response = self
            .request_once(
                method.clone(),
                url.clone(),
                payload.clone(),
                false,
                false,
                Some(&access_token),
            )
            .await?;

        let response = if Self::is_auth_failure(&response) {
            trace!(
                target: "yasweb::http",
                event = "authentication_retry",
                endpoint,
                previous_generation = generation,
                "YASWEB API AUTHENTICATION FAILURE DETECTED; REFRESHING SESSION"
            );
            let access_token = {
                let mut session = self.session.lock().await;
                if session.generation == generation {
                    let mut renewed = self.login_inner().await?;
                    renewed.generation = generation.saturating_add(1);
                    *session = renewed;
                    info!("YASWEB API session expired; login was repeated once");
                } else {
                    info!("YASWEB API session was renewed by another report task");
                }
                session.access_token.clone()
            };
            self.request_once(method, url, payload, false, false, Some(&access_token))
                .await?
        } else {
            response
        };

        self.response_data(response, endpoint).await
    }

    async fn auth_data(
        &self,
        method: Method,
        url: Url,
        payload: Option<Value>,
        encrypted_body: bool,
        endpoint: &str,
    ) -> Result<Value> {
        let response = self
            .request_once(method, url, payload, encrypted_body, true, None)
            .await?;
        self.response_data(response, endpoint).await
    }

    async fn login_inner(&self) -> Result<ApiSession> {
        let login_mode_url = api_url(
            &self.endpoints.auth,
            &format!("User/LoginMode/{}", self.employee_id),
        )?;
        let _login_mode = self
            .auth_data(Method::GET, login_mode_url, None, false, "User/LoginMode")
            .await?;

        let mut sites_url = api_url(&self.endpoints.auth, "Authentication/Sites/ByUser")?;
        sites_url
            .query_pairs_mut()
            .append_pair("userId", &self.employee_id);
        let sites_data = self
            .auth_data(
                Method::GET,
                sites_url,
                None,
                false,
                "Authentication/Sites/ByUser",
            )
            .await?;
        let sites = sites_data
            .as_array()
            .context("Yasweb Sites/ByUser response was not a list")?;
        let default_site = select_default_site(sites)?;
        let site_id = default_site
            .get("siteId")
            .and_then(value_as_i64)
            .context("Yasweb default site did not contain a numeric siteId")?;
        let site_name = default_site
            .get("siteName")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();

        let login_payload = json!({
            "userId": self.employee_id,
            "password": self.password,
            "isvalid": 0,
            "windowsLogin": "",
            "SessionId": "",
            "siteId": site_id
        });
        let login_url = api_url(&self.endpoints.auth, "Authentication/SignIn")?;
        let login_data = self
            .auth_data(
                Method::POST,
                login_url,
                Some(login_payload),
                true,
                "Authentication/SignIn",
            )
            .await?;

        let access_token = login_data
            .get("tokenData")
            .and_then(|value| value.get("accessToken"))
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(str::trim)
            .map(str::to_string)
            .context("Yasweb SignIn response did not contain a valid access token")?;
        let hospital_id = resolve_hospital_id(&login_data, site_id);
        Ok(ApiSession {
            employee_id: self.employee_id.clone(),
            site_name,
            hospital_id,
            access_token,
            generation: 0,
        })
    }

    async fn load_related_filter_options(
        &self,
        filters: &mut [Value],
        session: &ApiSession,
    ) -> Result<()> {
        let related = filters
            .iter()
            .enumerate()
            .filter_map(|(index, filter)| {
                let relation_id = filter
                    .get("relationParamId")
                    .and_then(value_as_i64)
                    .filter(|value| *value > 0)?;
                let child_id = filter.get("genReportListParamsId").and_then(value_as_i64)?;
                let relation_field = filter
                    .get("relationParamField")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                Some((index, relation_id, child_id, relation_field))
            })
            .collect::<Vec<_>>();

        for (index, relation_id, child_id, relation_field) in related {
            let parent_value = filters
                .iter()
                .find(|candidate| {
                    candidate
                        .get("genReportListParamsId")
                        .and_then(value_as_i64)
                        == Some(relation_id)
                        && candidate
                            .get("keyField")
                            .and_then(Value::as_str)
                            .is_some_and(|field| {
                                normalize_key(field) == normalize_key(&relation_field)
                            })
                })
                .and_then(|parent| parent.get("storedValue"))
                .filter(|value| !is_empty_value(Some(value)))
                .cloned();

            let Some(parent_value) = parent_value else {
                filters[index]["parameterSelectionData"] = json!([]);
                filters[index]["filteredParameterSelectionData"] = json!([]);
                continue;
            };
            let key_value = match parent_value {
                Value::Array(values) => values
                    .iter()
                    .map(|value| {
                        value
                            .as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| value.to_string())
                    })
                    .collect::<Vec<_>>()
                    .join(","),
                Value::String(value) => value.replace(['\'', '"'], ""),
                value => value.to_string(),
            };

            let relation_url = api_url(&self.endpoints.mis, "MISManager/GetMisRelationData")?;
            let relation_data = self
                .request_api(
                    Method::POST,
                    relation_url,
                    Some(json!({
                        "hospitalId": session.hospital_id.to_string(),
                        "loginHospitalId": session.hospital_id,
                        "empId": session.employee_id,
                        "keyValue": key_value,
                        "relationGenReportListParamsId": child_id
                    })),
                    "MISManager/GetMisRelationData",
                )
                .await?;
            let options = relation_data
                .get("getReportFilter")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|filter| {
                    filter
                        .get("parameterSelectionData")
                        .and_then(Value::as_array)
                })
                .flatten()
                .cloned()
                .collect::<Vec<_>>();
            filters[index]["parameterSelectionData"] = Value::Array(options.clone());
            filters[index]["filteredParameterSelectionData"] = Value::Array(options);
        }
        Ok(())
    }

    pub async fn execute_report(
        &self,
        report_name: &str,
        report_type: &str,
        configured_filters: &HashMap<String, String>,
        filter_settings: Option<&HashMap<String, FilterSettings>>,
    ) -> Result<ApiReportResult> {
        let session = self.session.lock().await.clone();
        let report_mode = report_mode(report_type)?;
        let report_list_url = api_url(&self.endpoints.mis, "MISManager/GetMISReportList")?;
        let report_list_payload = json!({
            "genReportListId": 0,
            "hospitalId": session.hospital_id.to_string(),
            "isAll": false,
            "empId": session.employee_id,
            "reportMode": report_mode
        });
        let report_list_data = self
            .request_api(
                Method::POST,
                report_list_url,
                Some(report_list_payload),
                "MISManager/GetMISReportList",
            )
            .await?;
        let report_list = report_list_data
            .as_array()
            .context("Yasweb GetMISReportList response was not a list")?;
        let report = find_report(report_list, report_name)?.clone();
        let report_id = report
            .get("genReportListId")
            .and_then(value_as_i64)
            .context("Selected Yasweb report did not contain genReportListId")?;
        trace!(
            target: "yasweb::workflow",
            event = "report_selected",
            report_name,
            report_id,
            report_mode,
            "YASWEB REPORT SELECTED"
        );

        let associated_url = api_url(&self.endpoints.mis, "MISManager/GetAssociatedMisReportList")?;
        let associated_data = self
            .request_api(
                Method::POST,
                associated_url,
                Some(json!({
                    "genReportListId": report_id,
                    "hospitalId": session.hospital_id.to_string()
                })),
                "MISManager/GetAssociatedMisReportList",
            )
            .await?;
        let associated_list = associated_data
            .as_array()
            .context("Yasweb GetAssociatedMisReportList response was not a list")?;
        let associated = select_associated_report(associated_list)?;
        let associated_id = associated
            .get("genReportListReportsId")
            .and_then(value_as_i64)
            .context("Selected associated report did not contain genReportListReportsId")?;
        let selected_report_id = associated
            .get("subReportId")
            .and_then(value_as_i64)
            .filter(|value| *value > 0)
            .unwrap_or(report_id);

        let filters_url = api_url(&self.endpoints.mis, "MISManager/GetSearchFilters")?;
        let filters_data = self
            .request_api(
                Method::POST,
                filters_url,
                Some(json!({
                    "genReportListId": selected_report_id,
                    "hospitalId": session.hospital_id.to_string(),
                    "empId": session.employee_id,
                    "loginHospitalId": session.hospital_id
                })),
                "MISManager/GetSearchFilters",
            )
            .await?;
        let mut report_filters = filters_data
            .get("getReportFilter")
            .and_then(Value::as_array)
            .cloned()
            .context("Yasweb GetSearchFilters response did not contain getReportFilter")?;
        if filters_data
            .get("validationResponse")
            .and_then(|value| value.get("messageType"))
            .and_then(Value::as_i64)
            == Some(3)
        {
            let validation =
                crate::yasweb::diagnostics::redact_json(&filters_data["validationResponse"]);
            warn!(
                target: "yasweb::workflow",
                event = "filter_metadata_validation_failed",
                validation = %validation,
                "YASWEB FILTER METADATA VALIDATION FAILED"
            );
            let message = filters_data["validationResponse"]["message"]
                .as_str()
                .unwrap_or("Yasweb rejected report filter metadata");
            bail!("{}", message);
        }
        let empty_settings = HashMap::new();
        let filter_settings = filter_settings.unwrap_or(&empty_settings);
        let _ = apply_filter_values(
            &mut report_filters,
            configured_filters,
            filter_settings,
            &session,
            false,
        )?;
        self.load_related_filter_options(&mut report_filters, &session)
            .await?;
        let discovered_filters = apply_filter_values(
            &mut report_filters,
            configured_filters,
            filter_settings,
            &session,
            true,
        )?;
        trace!(
            target: "yasweb::workflow",
            event = "report_filters_validated",
            configured_filter_count = configured_filters.len(),
            discovered_filter_count = discovered_filters.names.len(),
            filter_option_groups = discovered_filters.options.len(),
            "YASWEB REPORT FILTERS VALIDATED"
        );

        let columns_url = api_url(&self.endpoints.mis, "MISManager/GetreportColumns")?;
        let columns_data = self
            .request_api(
                Method::POST,
                columns_url,
                Some(json!({
                    "genReportListId": selected_report_id,
                    "hospitalId": session.hospital_id,
                    "genReportListReportsId": associated_id
                })),
                "MISManager/GetreportColumns",
            )
            .await?;
        let columns = columns_data
            .as_array()
            .cloned()
            .context("Yasweb GetreportColumns response was not a list")?;
        if columns.is_empty() {
            bail!(
                "Yasweb returned no column definitions for report '{}'",
                report_name
            );
        }

        let mut report_payload = report;
        let report_object = report_payload
            .as_object_mut()
            .context("Yasweb report metadata was not a JSON object")?;
        report_object.insert("queryString".to_string(), Value::Null);
        report_object.insert("rptPrivilegeName".to_string(), Value::Null);
        report_object.insert("spName".to_string(), Value::Null);
        report_object.insert(
            "hospitalId".to_string(),
            Value::Number(session.hospital_id.into()),
        );
        report_object.insert(
            "genReportListReportsId".to_string(),
            Value::Number(associated_id.into()),
        );
        report_object.insert(
            "loginUserId".to_string(),
            Value::String(session.employee_id.clone()),
        );
        if let Some(unique_id) = associated.get("reportUniqueId") {
            report_object.insert("reportUniqueId".to_string(), unique_id.clone());
        }
        let filters_for_request = normalize_filters_for_report_request(report_filters);
        report_object.insert(
            "getReportFilters".to_string(),
            Value::Array(filters_for_request),
        );

        let report_data_url = api_url(&self.endpoints.mis, "MISManager/GetReportData")?;
        let report_data = self
            .request_api(
                Method::POST,
                report_data_url,
                Some(report_payload),
                "MISManager/GetReportData",
            )
            .await?;
        if report_data
            .get("validationResponse")
            .and_then(|value| value.get("messageType"))
            .and_then(Value::as_i64)
            == Some(3)
        {
            let validation =
                crate::yasweb::diagnostics::redact_json(&report_data["validationResponse"]);
            warn!(
                target: "yasweb::workflow",
                event = "report_data_validation_failed",
                report_name,
                validation = %validation,
                "YASWEB REPORT DATA VALIDATION FAILED"
            );
            let message = report_data["validationResponse"]["message"]
                .as_str()
                .unwrap_or("Yasweb report validation failed");
            bail!(
                "Yasweb report '{}' validation failed: {}",
                report_name,
                message
            );
        }
        let rows = report_data
            .get("reportData")
            .and_then(Value::as_array)
            .cloned()
            .context("Yasweb GetReportData response did not contain reportData")?;
        if rows.is_empty() {
            warn!(
                target: "yasweb::workflow",
                event = "report_data_empty",
                report_name,
                columns = columns.len(),
                "YASWEB REPORT RETURNED ZERO ROWS"
            );
            bail!(
                "Yasweb report '{}' returned no data for the selected filters",
                report_name
            );
        }
        trace!(
            target: "yasweb::workflow",
            event = "report_data_accepted",
            report_name,
            rows = rows.len(),
            columns = columns.len(),
            "YASWEB REPORT DATA ACCEPTED"
        );

        info!(
            "YASWEB API report completed: report='{}' rows={} columns={}",
            report_name,
            rows.len(),
            columns.len()
        );
        let from_date = configured_date_filter_value(configured_filters, "fromdate");
        let to_date = configured_date_filter_value(configured_filters, "todate");
        Ok(ApiReportResult {
            columns,
            rows,
            discovered_filters,
            hospital_name: session.site_name,
            report_name: report_name.to_string(),
            date_range: format!("FROM_DATE: {}, TO_DATE: {}", from_date, to_date),
            employee_id: session.employee_id,
        })
    }
}

fn value_as_i64(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str().and_then(|text| text.parse::<i64>().ok()))
}

fn resolve_hospital_id(login_data: &Value, selected_site_id: i64) -> i64 {
    login_data
        .get("hospitalId")
        .and_then(value_as_i64)
        .filter(|hospital_id| *hospital_id > 0)
        .unwrap_or(selected_site_id)
}

fn select_default_site(sites: &[Value]) -> Result<&Value> {
    let defaults = sites
        .iter()
        .filter(|site| {
            site.get("isDefaultSite")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        })
        .collect::<Vec<_>>();
    match defaults.as_slice() {
        [site] => Ok(*site),
        [] => bail!(
            "Yasweb returned {} sites but none is marked as the default site",
            sites.len()
        ),
        _ => bail!(
            "Yasweb returned {} default sites; configure exactly one default site for this employee",
            defaults.len()
        ),
    }
}

fn report_mode(report_type: &str) -> Result<i64> {
    match report_type.trim().to_ascii_lowercase().as_str() {
        "standard report" | "standard" => Ok(1),
        "report manager" | "reportmanger" | "report manager report" => Ok(3),
        other => bail!(
            "Yasweb API mode does not support report type '{}'; expected Standard Report or Report Manager",
            other
        ),
    }
}

fn configured_date_filter_value<'a>(filters: &'a HashMap<String, String>, wanted: &str) -> &'a str {
    filters
        .iter()
        .find(|(key, value)| normalize_key(key) == wanted && !value.trim().is_empty())
        .map(|(_, value)| value.as_str())
        .unwrap_or("")
}

fn normalize_key(value: &str) -> String {
    value
        .chars()
        .filter(|character| character.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn find_report<'a>(reports: &'a [Value], report_name: &str) -> Result<&'a Value> {
    let wanted = normalize_key(report_name);
    let matches = reports
        .iter()
        .filter(|report| {
            report
                .get("reportName")
                .and_then(Value::as_str)
                .is_some_and(|name| normalize_key(name) == wanted)
        })
        .collect::<Vec<_>>();
    match matches.as_slice() {
        [report] => Ok(*report),
        [] => bail!(
            "Yasweb API could not find report '{}' in the selected report mode",
            report_name
        ),
        _ => bail!(
            "Yasweb API found multiple reports named '{}'; refusing an ambiguous match",
            report_name
        ),
    }
}

fn select_associated_report(reports: &[Value]) -> Result<&Value> {
    if reports.is_empty() {
        bail!("Yasweb report has no associated report definition");
    }
    let defaults = reports
        .iter()
        .filter(|report| report.get("isDefault").and_then(value_as_i64) == Some(1))
        .collect::<Vec<_>>();
    match defaults.as_slice() {
        [report] => Ok(*report),
        [] if reports.len() == 1 => Ok(&reports[0]),
        [] => bail!(
            "Yasweb report has {} associated definitions but none is marked as default",
            reports.len()
        ),
        _ => bail!(
            "Yasweb report has multiple default associated definitions; refusing an ambiguous selection"
        ),
    }
}

fn is_mandatory(filter: &Value) -> bool {
    filter
        .get("isMandatory")
        .and_then(Value::as_bool)
        .or_else(|| {
            filter
                .get("isMandatory")
                .and_then(Value::as_i64)
                .map(|value| value != 0)
        })
        .unwrap_or(false)
}

fn is_empty_value(value: Option<&Value>) -> bool {
    value.is_none_or(|value| {
        value.is_null() || value.as_str().is_some_and(|text| text.trim().is_empty())
    })
}

fn is_hospital_filter(filter: &Value) -> bool {
    let label = filter
        .get("labelName")
        .and_then(Value::as_str)
        .map(normalize_key)
        .unwrap_or_default();
    let parameter = filter
        .get("spParamsName")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_ascii_uppercase();
    label.contains("hospital") || parameter == "SITE" || parameter == "HOSPITAL_ID"
}

fn is_end_date_filter(label: &str) -> bool {
    let normalized = normalize_key(label);
    normalized == "todate" || normalized.ends_with("todate") || normalized.contains("enddate")
}

fn local_naive_datetime_to_utc(value: DateTime) -> String {
    value
        .to_zoned_datetime(TimeZone::system())
        .map(|local| {
            local
                .timestamp()
                .strftime("%Y-%m-%dT%H:%M:%S%.3fZ")
                .to_string()
        })
        .unwrap_or_else(|_| value.to_string())
}

fn normalize_api_date(label: &str, value: &str) -> String {
    if let Ok(parsed) = value.parse::<Timestamp>() {
        let local = parsed.to_zoned_datetime(TimeZone::system());
        // The CLI end-date represents a calendar day, not a time-of-day.
        // Normalize the legacy 23:59:00 boundary to the browser's inclusive
        // end-of-day value while preserving other explicit times.
        if is_end_date_filter(label) && local.strftime("%H:%M:%S%.3f").to_string() == "23:59:00.000"
        {
            let end_of_day = local.date().at(23, 59, 59, 999_000_000);
            return local_naive_datetime_to_utc(end_of_day);
        }
        return parsed.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string();
    }
    for format in [
        "%d-%b-%Y %H:%M",
        "%d-%b-%Y %H:%M:%S",
        "%d-%m-%Y %H:%M",
        "%d-%m-%Y %H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(parsed) = DateTime::strptime(format, value) {
            return local_naive_datetime_to_utc(parsed);
        }
    }

    let date = Date::strptime("%Y-%m-%d", value)
        .ok()
        .or_else(|| Date::strptime("%d-%b-%Y", value).ok())
        .or_else(|| Date::strptime("%d-%m-%Y", value).ok())
        .or_else(|| crm_tool::utils::parse_flexible_date(value));
    if let Some(date) = date {
        let (hour, minute, second, millis) = if is_end_date_filter(label) {
            (23, 59, 59, 999)
        } else {
            (0, 0, 0, 0)
        };
        let parsed = date.at(hour as i8, minute as i8, second as i8, millis * 1_000_000);
        return local_naive_datetime_to_utc(parsed);
    }
    value.to_string()
}

fn option_value<'a>(option: &'a Value, field: Option<&str>) -> Option<&'a Value> {
    let field = field?;
    option
        .as_object()?
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(field))
        .map(|(_, value)| value)
}

fn map_filter_option(filter: &Value, raw_value: &str) -> Option<(String, String)> {
    let options = filter.get("parameterSelectionData")?.as_array()?;
    if options.is_empty() {
        return None;
    }
    let key_field = filter.get("keyField").and_then(Value::as_str);
    let value_field = filter.get("valueField").and_then(Value::as_str);
    let wanted = normalize_key(raw_value);
    let selected = options.iter().find(|option| {
        option_value(option, key_field)
            .or_else(|| option_value(option, value_field))
            .is_some_and(|value| {
                value
                    .as_str()
                    .map(normalize_key)
                    .unwrap_or_else(|| value.to_string())
                    == wanted
            })
            || option_value(option, value_field).is_some_and(|value| {
                value
                    .as_str()
                    .map(normalize_key)
                    .unwrap_or_else(|| value.to_string())
                    == wanted
            })
    })?;
    let stored_value = option_value(selected, key_field)?;
    let display_value =
        option_value(selected, value_field).or_else(|| option_value(selected, key_field))?;
    let stored = stored_value
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| stored_value.to_string());
    let display = display_value
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| display_value.to_string());
    Some((stored, display))
}

fn map_filter_value(
    filter: &Value,
    raw_value: &str,
    control_type: i64,
) -> Option<(String, String)> {
    if matches!(control_type, 2 | 10) {
        let selections = raw_value
            .split(',')
            .map(|value| value.trim().trim_matches('\'').trim_matches('"'))
            .filter(|value| !value.is_empty())
            .map(|value| map_filter_option(filter, value))
            .collect::<Option<Vec<_>>>()?;
        if selections.is_empty() {
            return None;
        }
        let stored = selections
            .iter()
            .map(|(value, _)| format!("'{}'", value))
            .collect::<Vec<_>>()
            .join(",");
        let display = selections
            .into_iter()
            .map(|(_, label)| label)
            .collect::<Vec<_>>()
            .join(",");
        Some((stored, display))
    } else {
        map_filter_option(filter, raw_value)
    }
}

fn apply_filter_values(
    filters: &mut [Value],
    configured: &HashMap<String, String>,
    configured_settings: &HashMap<String, FilterSettings>,
    session: &ApiSession,
    validate_required: bool,
) -> Result<DiscoveredReportFilters> {
    let mut consumed = HashSet::new();
    let mut discovered = DiscoveredReportFilters::default();
    let now = Timestamp::now();

    for filter in filters.iter_mut() {
        let snapshot = filter.clone();
        let label = snapshot
            .get("labelName")
            .and_then(Value::as_str)
            .unwrap_or("Unnamed filter")
            .to_string();
        let parameter = snapshot
            .get("spParamsName")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let key_field = snapshot
            .get("keyField")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let normalized_names = [
            normalize_key(&label),
            normalize_key(&parameter),
            normalize_key(&key_field),
        ];
        let matches = configured
            .iter()
            .filter(|(key, _)| normalized_names.contains(&normalize_key(key)))
            .collect::<Vec<_>>();
        if matches.len() > 1 {
            bail!(
                "Multiple configured Yasweb filters map to API parameter '{}'",
                label
            );
        }

        let control_type = snapshot
            .get("controlTypeId")
            .and_then(Value::as_i64)
            .unwrap_or_default();
        // Explicit per-report settings override MIS metadata; unset settings inherit it.
        let configured_mandatory = configured_settings
            .iter()
            .find(|(key, _)| normalized_names.contains(&normalize_key(key)))
            .and_then(|(_, settings)| settings.mandatory);
        let mandatory = configured_mandatory.unwrap_or_else(|| is_mandatory(&snapshot));
        let hospital_filter = is_hospital_filter(&snapshot);
        let mut stored_value = snapshot.get("storedValue").cloned().unwrap_or(Value::Null);
        let mut stored_text = snapshot
            .get("storedValueText")
            .cloned()
            .unwrap_or(Value::Null);

        if let Some((configured_key, configured_value)) = matches.first() {
            consumed.insert((*configured_key).clone());
            let configured_value = configured_value.trim();
            if configured_value.is_empty() {
                stored_value = Value::Null;
                stored_text = Value::Null;
            } else if matches!(control_type, 0 | 4) {
                let date = normalize_api_date(&label, configured_value);
                stored_value = Value::String(date.clone());
                stored_text = Value::String(date);
            } else if let Some((mapped_value, mapped_text)) =
                map_filter_value(&snapshot, configured_value, control_type)
            {
                stored_value = Value::String(mapped_value);
                stored_text = Value::String(mapped_text);
            } else if is_hospital_filter(&snapshot)
                && normalize_key(configured_value) == normalize_key(&session.site_name)
            {
                stored_value = Value::String(session.hospital_id.to_string());
                stored_text = Value::String(session.site_name.clone());
            } else if matches!(control_type, 2 | 3 | 7 | 8 | 10)
                && validate_required
                && configured_value.parse::<i64>().is_err()
            {
                bail!(
                    "Could not map dropdown value for Yasweb API filter '{}'; its option data was not returned by the MIS API",
                    label
                );
            } else {
                stored_value = Value::String(configured_value.to_string());
                stored_text = Value::String(configured_value.to_string());
            }
        } else if hospital_filter && is_empty_value(Some(&stored_value)) {
            stored_value = Value::String(session.hospital_id.to_string());
            stored_text = Value::String(session.site_name.clone());
        } else if mandatory && matches!(control_type, 0 | 4) && is_empty_value(Some(&stored_value))
        {
            let date = if control_type == 4 {
                let end = is_end_date_filter(&label);
                let (hour, minute, second, millis) =
                    if end { (23, 59, 59, 999) } else { (0, 0, 0, 0) };
                let date = ZonedDateTime::now().date();
                local_naive_datetime_to_utc(date.at(
                    hour as i8,
                    minute as i8,
                    second as i8,
                    millis * 1_000_000,
                ))
            } else {
                now.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
            };
            stored_value = Value::String(date.clone());
            stored_text = Value::String(date);
        } else if mandatory && control_type == 3 && is_empty_value(Some(&stored_value)) {
            if let Some(options) = snapshot
                .get("parameterSelectionData")
                .and_then(Value::as_array)
                .filter(|options| options.len() == 1)
            {
                if let Some(value) = option_value(
                    &options[0],
                    snapshot.get("keyField").and_then(Value::as_str),
                ) {
                    stored_value = value.clone();
                    stored_text = option_value(
                        &options[0],
                        snapshot.get("valueField").and_then(Value::as_str),
                    )
                    .cloned()
                    .unwrap_or_else(|| value.clone());
                }
            }
        }

        if validate_required && mandatory && is_empty_value(Some(&stored_value)) {
            bail!(
                "Required Yasweb API filter '{}' has no configured or default value",
                label
            );
        }

        let object = filter
            .as_object_mut()
            .context("Yasweb filter definition was not a JSON object")?;
        object.insert("storedValue".to_string(), stored_value);
        object.insert("storedValueText".to_string(), stored_text);

        if !label.trim().is_empty() {
            discovered.names.push(label.clone());
        }
        if let Some(options) = snapshot
            .get("parameterSelectionData")
            .and_then(Value::as_array)
        {
            let value_field = snapshot.get("valueField").and_then(Value::as_str);
            let option_values = options
                .iter()
                .filter_map(|option| option_value(option, value_field))
                .map(|value| {
                    value
                        .as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| value.to_string())
                })
                .filter(|value| !value.trim().is_empty())
                .collect::<Vec<_>>();
            if !option_values.is_empty() {
                discovered.options.insert(label, option_values);
            }
        }
    }

    // Legacy/browser-only filter keys may remain in the per-report config.
    // Empty values are harmless when the API metadata does not expose them;
    // a non-empty value still requires an explicit API mapping.
    let unknown = configured
        .iter()
        .filter(|(key, value)| !consumed.contains(*key) && !value.trim().is_empty())
        .map(|(key, _)| key.to_string())
        .collect::<Vec<_>>();
    if !unknown.is_empty() {
        bail!(
            "Configured Yasweb filters have values but were not found in API metadata: {}",
            unknown.join(", ")
        );
    }
    Ok(discovered)
}

/// Normalize values to the string contract required by MIS GetReportData.
/// This operates on the outbound copy only; server metadata and filter state stay intact.
fn normalize_filters_for_report_request(filters: Vec<Value>) -> Vec<Value> {
    filters
        .into_iter()
        .map(|mut filter| {
            if let Some(object) = filter.as_object_mut() {
                if let Some(value) = object.get("storedValue") {
                    if !value.is_null() && !value.is_string() {
                        let string_value = value.to_string();
                        object.insert("storedValue".to_string(), Value::String(string_value));
                    }
                }
                // MIS single-select controls serialize the selected key as both
                // storedValue and storedValueText (for example Resource Category).
                // Preserve descriptive text for other control types such as Hospital.
                match object.get("controlTypeId").and_then(Value::as_i64) {
                    Some(3) => {
                        if let Some(value) =
                            object.get("storedValue").filter(|value| !value.is_null())
                        {
                            let text = value
                                .as_str()
                                .map(str::to_string)
                                .unwrap_or_else(|| value.to_string());
                            object.insert("storedValueText".to_string(), Value::String(text));
                        }
                    }
                    // The browser serializes an empty text control as null + "".
                    Some(6) if object.get("storedValue").is_none_or(Value::is_null) => {
                        object.insert("storedValueText".to_string(), Value::String(String::new()));
                    }
                    _ => {}
                }
                object.insert("parameterSelectionData".to_string(), Value::Null);
                object.insert("filteredParameterSelectionData".to_string(), Value::Null);
            }
            filter
        })
        .collect()
}

fn write_cell(
    worksheet: &mut rust_xlsxwriter::Worksheet,
    row: u32,
    column: u16,
    value: Option<&Value>,
    fallback: Option<String>,
) -> Result<()> {
    match value {
        Some(Value::Null) | None => {
            if let Some(value) = fallback {
                worksheet.write_string(row, column, value)?;
            }
        }
        Some(Value::String(value)) => {
            worksheet.write_string(row, column, value)?;
        }
        Some(Value::Bool(value)) => {
            worksheet.write_boolean(row, column, *value)?;
        }
        Some(Value::Number(number)) => {
            if let Some(value) = number.as_i64() {
                if value.unsigned_abs() <= MAX_SAFE_EXCEL_INTEGER {
                    worksheet.write_number(row, column, value as f64)?;
                } else {
                    worksheet.write_string(row, column, value.to_string())?;
                }
            } else if let Some(value) = number.as_u64() {
                if value <= MAX_SAFE_EXCEL_INTEGER {
                    worksheet.write_number(row, column, value as f64)?;
                } else {
                    worksheet.write_string(row, column, value.to_string())?;
                }
            } else if let Some(value) = number.as_f64() {
                worksheet.write_number(row, column, value)?;
            } else {
                worksheet.write_string(row, column, number.to_string())?;
            }
        }
        Some(value @ (Value::Array(_) | Value::Object(_))) => {
            worksheet.write_string(row, column, serde_json::to_string(value)?)?;
        }
    }
    Ok(())
}

const MAX_EXCEL_DATA_ROWS: usize = 1_048_568;

fn visible_report_columns(report: &ApiReportResult) -> Result<Vec<Value>> {
    let columns = report
        .columns
        .iter()
        .filter(|column| {
            column
                .get("displayVisibility")
                .and_then(Value::as_i64)
                .unwrap_or(1)
                == 1
        })
        .cloned()
        .collect::<Vec<_>>();
    if columns.is_empty() {
        bail!("Yasweb report has no visible columns to export");
    }
    for column in &columns {
        column
            .get("columnName")
            .and_then(Value::as_str)
            .context("Yasweb column metadata is missing columnName")?;
    }
    Ok(columns)
}

fn export_column_name(column: &Value) -> Result<&str> {
    let field = column
        .get("columnName")
        .and_then(Value::as_str)
        .context("Yasweb column metadata is missing columnName")?;
    if field.eq_ignore_ascii_case("SLNO") {
        Ok("S#")
    } else {
        Ok(column
            .get("displayName")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .unwrap_or(field))
    }
}

fn report_cell_value<'a>(
    object: &'a serde_json::Map<String, Value>,
    field: &str,
) -> Option<&'a Value> {
    object.get(field).or_else(|| {
        object
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(field))
            .map(|(_, value)| value)
    })
}

fn csv_cell_value(value: Option<&Value>, fallback: Option<String>) -> Result<String> {
    match value {
        Some(Value::Null) | None => Ok(fallback.unwrap_or_default()),
        Some(Value::String(value)) => Ok(value.clone()),
        Some(Value::Bool(value)) => Ok(value.to_string()),
        Some(Value::Number(value)) => Ok(value.to_string()),
        Some(value @ (Value::Array(_) | Value::Object(_))) => Ok(serde_json::to_string(value)?),
    }
}

pub fn write_report_csv(report: &ApiReportResult, output_path: &Path) -> Result<()> {
    let columns = visible_report_columns(report)?;
    let has_serial_values = report.rows.first().is_some_and(|row| {
        row.as_object()
            .is_some_and(|object| object.keys().any(|key| key.eq_ignore_ascii_case("SLNO")))
    });
    let server_has_serial_column = columns.iter().any(|column| {
        column
            .get("columnName")
            .and_then(Value::as_str)
            .is_some_and(|name| name.eq_ignore_ascii_case("SLNO"))
    });
    let add_synthetic_serial = has_serial_values && !server_has_serial_column;

    let file = File::create(output_path).with_context(|| {
        format!(
            "Could not create Yasweb CSV output at {}",
            output_path.display()
        )
    })?;
    // UTF-8 BOM keeps Arabic text readable when opened directly in desktop Excel.
    let mut file = file;
    file.write_all(b"\xEF\xBB\xBF")?;
    let mut writer = csv::WriterBuilder::new()
        .has_headers(false)
        .from_writer(BufWriter::new(file));
    let mut headers = Vec::with_capacity(columns.len() + usize::from(add_synthetic_serial));
    if add_synthetic_serial {
        headers.push("S#".to_string());
    }
    for column in &columns {
        headers.push(export_column_name(column)?.to_string());
    }
    writer.write_record(&headers)?;

    for (row_index, row) in report.rows.iter().enumerate() {
        let object = row
            .as_object()
            .context("Yasweb reportData contained a non-object row")?;
        let mut record = Vec::with_capacity(headers.len());
        if add_synthetic_serial {
            let serial = object
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case("SLNO"))
                .map(|(_, value)| value);
            record.push(csv_cell_value(serial, Some((row_index + 1).to_string()))?);
        }
        for column in &columns {
            let field = column
                .get("columnName")
                .and_then(Value::as_str)
                .context("Yasweb column metadata is missing columnName")?;
            let value = report_cell_value(object, field);
            let fallback = field
                .eq_ignore_ascii_case("SLNO")
                .then(|| (row_index + 1).to_string());
            record.push(csv_cell_value(value, fallback)?);
        }
        writer.write_record(&record)?;
    }
    writer
        .flush()
        .context("Failed to flush Yasweb CSV output")?;
    Ok(())
}

/// Compatibility wrapper for callers/tests that use the default XLSX layout.
pub fn write_report_xlsx(report: &ApiReportResult, output_path: &Path) -> Result<()> {
    write_report_xlsx_with_options(
        report,
        output_path,
        &crate::yasweb::config::XlsxExportConfig::default(),
    )
}

pub fn write_report_xlsx_with_options(
    report: &ApiReportResult,
    output_path: &Path,
    options: &crate::yasweb::config::XlsxExportConfig,
) -> Result<()> {
    if report.rows.len() > MAX_EXCEL_DATA_ROWS && !options.split_worksheets {
        bail!("Yasweb report exceeds the maximum number of Excel data rows and XLSX worksheet splitting is disabled");
    }
    if !(1..=MAX_EXCEL_DATA_ROWS).contains(&options.max_rows_per_sheet) {
        bail!("Yasweb XLSX max_rows_per_sheet must be between 1 and 1048568");
    }
    let rows_per_sheet = if options.split_worksheets {
        options.max_rows_per_sheet
    } else {
        MAX_EXCEL_DATA_ROWS
    };
    let has_serial_values = report.rows.first().is_some_and(|row| {
        row.as_object()
            .is_some_and(|object| object.keys().any(|key| key.eq_ignore_ascii_case("SLNO")))
    });
    // Preserve the exact visible-column sequence returned by MIS metadata.
    let columns = visible_report_columns(report)?;
    let server_has_serial_column = columns.iter().any(|column| {
        column
            .get("columnName")
            .and_then(Value::as_str)
            .is_some_and(|name| name.eq_ignore_ascii_case("SLNO"))
    });
    let add_synthetic_serial = has_serial_values && !server_has_serial_column;
    let output_column_count = columns.len() + usize::from(add_synthetic_serial);
    let last_column = u16::try_from(output_column_count - 1)
        .context("Yasweb report contains too many Excel columns")?;

    let title_format = Format::new()
        .set_font_name("Segoe UI Light")
        .set_font_size(22.0)
        .set_align(FormatAlign::Center);
    let subtitle_format = Format::new()
        .set_font_name("Segoe UI")
        .set_font_size(14.0)
        .set_align(FormatAlign::Center);
    let date_format = Format::new()
        .set_font_name("Segoe UI")
        .set_font_size(12.0)
        .set_italic()
        .set_align(FormatAlign::Left)
        .set_text_wrap();
    let header_format = Format::new()
        .set_bold()
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::Top)
        .set_text_wrap();
    let data_format = Format::new()
        .set_font_name("Calibri")
        .set_font_size(11.0)
        .set_align(FormatAlign::Top)
        .set_text_wrap();
    let footer_format = Format::new()
        .set_italic()
        .set_font_color(Color::RGB(0xBFBFBF))
        .set_align(FormatAlign::Right);

    let mut workbook = Workbook::new();
    let sheet_count = report.rows.len().div_ceil(rows_per_sheet).max(1);
    for sheet_index in 0..sheet_count {
        let start = sheet_index * rows_per_sheet;
        let end = (start + rows_per_sheet).min(report.rows.len());
        let rows = &report.rows[start..end];
        let worksheet = workbook.add_worksheet();
        let sheet_name = if sheet_index == 0 {
            "MIS_Report".to_string()
        } else {
            format!("MIS_Report_{}", sheet_index + 1)
        };
        worksheet.set_name(&sheet_name)?;

        if last_column == 0 {
            worksheet.write_string_with_format(1, 0, &report.hospital_name, &title_format)?;
        } else {
            worksheet.merge_range(1, 0, 1, last_column, &report.hospital_name, &title_format)?;
        }
        if last_column == 0 {
            worksheet.write_string_with_format(2, 0, &report.report_name, &subtitle_format)?;
        } else {
            worksheet.merge_range(2, 0, 2, last_column, &report.report_name, &subtitle_format)?;
        }
        if last_column == 0 {
            worksheet.write_string_with_format(3, 0, &report.date_range, &date_format)?;
        } else {
            worksheet.merge_range(3, 0, 3, last_column, &report.date_range, &date_format)?;
        }
        let header_row = 5u32;
        let first_data_row = header_row + 1;
        let mut output_column = 0u16;
        if add_synthetic_serial {
            worksheet.write_string_with_format(header_row, output_column, "S#", &header_format)?;
            worksheet.set_column_width(output_column, 10.0)?;
            output_column += 1;
        }
        for column in &columns {
            let field = column
                .get("columnName")
                .and_then(Value::as_str)
                .context("Yasweb column metadata is missing columnName")?;
            let name = export_column_name(column)?;
            worksheet.write_string_with_format(header_row, output_column, name, &header_format)?;
            let data_width = rows
                .iter()
                .filter_map(Value::as_object)
                .filter_map(|object| report_cell_value(object, field))
                .map(|value| value.to_string().chars().count())
                .max()
                .unwrap_or_default();
            let width =
                ((name.chars().count().max(data_width) as f64) * 0.8 + 2.0).clamp(10.0, 50.0);
            worksheet.set_column_width(output_column, width)?;
            output_column = output_column
                .checked_add(1)
                .context("Yasweb report contains too many Excel columns")?;
        }
        for (local_index, row) in rows.iter().enumerate() {
            let global_index = start + local_index;
            let row_number = first_data_row
                .checked_add(
                    u32::try_from(local_index)
                        .context("Yasweb report row index exceeds Excel limits")?,
                )
                .context("Yasweb report row index exceeds Excel limits")?;
            let object = row
                .as_object()
                .context("Yasweb reportData contained a non-object row")?;
            let mut column_index = 0u16;
            if add_synthetic_serial {
                let serial = object
                    .iter()
                    .find(|(key, _)| key.eq_ignore_ascii_case("SLNO"))
                    .map(|(_, value)| value);
                write_cell(
                    worksheet,
                    row_number,
                    column_index,
                    serial,
                    Some((global_index + 1).to_string()),
                )?;
                worksheet.set_cell_format(row_number, column_index, &data_format)?;
                column_index += 1;
            }
            for column in &columns {
                let field = column
                    .get("columnName")
                    .and_then(Value::as_str)
                    .context("Yasweb column metadata is missing columnName")?;
                let value = report_cell_value(object, field);
                write_cell(
                    worksheet,
                    row_number,
                    column_index,
                    value,
                    field
                        .eq_ignore_ascii_case("SLNO")
                        .then(|| (global_index + 1).to_string()),
                )?;
                worksheet.set_cell_format(row_number, column_index, &data_format)?;
                column_index = column_index
                    .checked_add(1)
                    .context("Yasweb report contains too many Excel columns")?;
            }
        }
        let footer_row = first_data_row
            .checked_add(
                u32::try_from(rows.len())
                    .context("Yasweb report row count exceeds Excel limits")?,
            )
            .and_then(|row| row.checked_add(1))
            .context("Yasweb report footer row exceeds Excel limits")?;
        let timestamp = ZonedDateTime::now().strftime("%d-%b-%Y %H:%M");
        let footer = format!("{}   {}", timestamp, report.employee_id);
        if last_column == 0 {
            worksheet.write_string_with_format(footer_row, 0, &footer, &footer_format)?;
        } else {
            worksheet.merge_range(
                footer_row,
                0,
                footer_row,
                last_column,
                &footer,
                &footer_format,
            )?;
        }
        worksheet.set_row_height(1, 30)?;
        worksheet.set_freeze_panes(first_data_row, 0)?;
    }
    workbook.save(output_path).with_context(|| {
        format!(
            "Could not write Yasweb XLSX output to {}",
            output_path.display()
        )
    })
}

pub fn write_report_export(
    report: &ApiReportResult,
    output_path: &Path,
    options: &crate::yasweb::config::ApiExportConfig,
) -> Result<()> {
    match options.format.trim().to_ascii_lowercase().as_str() {
        "xlsx" => write_report_xlsx_with_options(report, output_path, &options.xlsx),
        "csv" => write_report_csv(report, output_path),
        other => bail!(
            "Unsupported Yasweb API export format '{}'; expected 'xlsx' or 'csv'",
            other
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use calamine::Reader;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    #[tokio::test]
    async fn unauthorized_mis_request_relogs_in_and_retries_with_fresh_bearer_token() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let expected_origin = format!("http://{address}");
        let expected_referer = format!("{expected_origin}/");
        let server = tokio::spawn(async move {
            let expected = [
                (
                    "POST /api/v1/MISManager/GetMISReportList",
                    Some("Bearer old-token"),
                    "401 Unauthorized",
                    r#"{"message":"The access token provided is empty or not valid."}"#,
                ),
                (
                    "GET /api/v1/User/LoginMode/00003245",
                    None,
                    "200 OK",
                    r#"{"status":200,"data":{}}"#,
                ),
                (
                    "GET /api/v1/Authentication/Sites/ByUser?userId=00003245",
                    None,
                    "200 OK",
                    r#"{"status":200,"data":[{"siteId":7,"siteName":"Default","isDefaultSite":true}]}"#,
                ),
                (
                    "POST /api/v1/Authentication/SignIn",
                    None,
                    "200 OK",
                    r#"{"status":200,"data":{"tokenData":{"accessToken":"fresh-token"},"hospitalId":7}}"#,
                ),
                (
                    "POST /api/v1/MISManager/GetMISReportList",
                    Some("Bearer fresh-token"),
                    "200 OK",
                    r#"{"status":200,"data":[{"reportName":"OPD"}]}"#,
                ),
            ];

            for (expected_path, expected_auth, status, body) in expected {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                let mut header_end = None;
                let mut content_length = 0usize;
                loop {
                    let mut chunk = [0u8; 4096];
                    let read = stream.read(&mut chunk).await.unwrap();
                    assert!(read > 0, "client closed before sending a complete request");
                    request.extend_from_slice(&chunk[..read]);
                    if header_end.is_none() {
                        if let Some(position) =
                            request.windows(4).position(|window| window == b"\r\n\r\n")
                        {
                            let headers = String::from_utf8_lossy(&request[..position]);
                            content_length = headers
                                .lines()
                                .find_map(|line| {
                                    let (name, value) = line.split_once(':')?;
                                    name.eq_ignore_ascii_case("content-length")
                                        .then(|| value.trim().parse::<usize>().ok())
                                        .flatten()
                                })
                                .unwrap_or(0);
                            header_end = Some(position + 4);
                        }
                    }
                    if header_end.is_some_and(|end| request.len() >= end + content_length) {
                        break;
                    }
                }

                let header_end = header_end.unwrap();
                let headers = String::from_utf8_lossy(&request[..header_end]);
                let request_line = headers.lines().next().unwrap_or_default();
                assert!(
                    request_line.starts_with(expected_path),
                    "unexpected request: {request_line}; expected {expected_path}"
                );
                let authorization = headers.lines().find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("authorization")
                        .then(|| value.trim().to_string())
                });
                assert_eq!(authorization.as_deref(), expected_auth);
                let header_value = |wanted: &str| {
                    headers.lines().find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case(wanted)
                            .then(|| value.trim().to_string())
                    })
                };
                assert_eq!(
                    header_value("accept").as_deref(),
                    Some("application/json, text/plain, */*")
                );
                assert_eq!(
                    header_value("origin").as_deref(),
                    Some(expected_origin.as_str())
                );
                assert_eq!(
                    header_value("referer").as_deref(),
                    Some(expected_referer.as_str())
                );

                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).await.unwrap();
            }
        });

        let base = Url::parse(&format!("http://{address}/api/v1")).unwrap();
        let client = ApiClient {
            http: reqwest::Client::new(),
            endpoints: ApiEndpoints {
                portal: Url::parse(&format!("http://{address}/")).unwrap(),
                auth: base.clone(),
                mis: base,
            },
            tenant_id: "tenant".to_string(),
            employee_id: "00003245".to_string(),
            password: "test-password".to_string(),
            session: Mutex::new(ApiSession {
                employee_id: "00003245".to_string(),
                site_name: "Default".to_string(),
                hospital_id: 7,
                access_token: "old-token".to_string(),
                generation: 0,
            }),
            public_key: Mutex::new(None),
        };

        let url = api_url(&client.endpoints.mis, "MISManager/GetMISReportList").unwrap();
        let data = client
            .request_api(
                Method::POST,
                url,
                Some(json!({"reportMode": 1})),
                "MISManager/GetMISReportList",
            )
            .await
            .unwrap();

        assert_eq!(data[0]["reportName"], "OPD");
        assert_eq!(client.session.lock().await.access_token, "fresh-token");
        server.await.unwrap();
    }

    #[test]
    fn derives_auth_and_mis_endpoints_from_portal_url() {
        let endpoints = derive_endpoints("https://yasweb.example.test:8030/").unwrap();
        assert_eq!(
            endpoints.auth.as_str(),
            "https://yasweb.example.test:8036/api/v1"
        );
        assert_eq!(
            endpoints.mis.as_str(),
            "https://yasweb.example.test:8078/api/v1"
        );
    }

    #[test]
    fn login_payload_encryption_matches_the_web_client_protocol() {
        let payload = json!({
            "userId": "test",
            "password": "secret",
            "isvalid": 0,
            "windowsLogin": "",
            "SessionId": "",
            "siteId": 1
        });
        assert_eq!(
            encrypt_signin_payload(&payload).unwrap(),
            "ulwo+Iv1t6UPpkb9s+qLXAMAkgtEFWI7fxrDDiRP4d4Hl4f7jh4zacpD735EsC84QGC/aW19CkDRDf20fILF8+g2yGhmXQ9Y1mqKggn2++0ewLqjzhmNP9e73deP42fR"
        );
    }

    #[test]
    fn zero_hospital_id_falls_back_to_the_selected_site_id() {
        assert_eq!(resolve_hospital_id(&json!({"hospitalId": 0}), 1), 1);
        assert_eq!(resolve_hospital_id(&json!({"hospitalId": null}), 1), 1);
        assert_eq!(resolve_hospital_id(&json!({"hospitalId": 9}), 1), 9);
        assert_eq!(resolve_hospital_id(&json!({}), 1), 1);
    }

    #[test]
    fn default_site_must_be_unique() {
        let sites = vec![
            json!({"siteId": 1, "siteName": "Default", "isDefaultSite": true}),
            json!({"siteId": 2, "siteName": "Other", "isDefaultSite": false}),
        ];
        assert_eq!(
            value_as_i64(select_default_site(&sites).unwrap().get("siteId").unwrap()),
            Some(1)
        );
        let no_default = vec![json!({"siteId": 1, "isDefaultSite": false})];
        assert!(select_default_site(&no_default).is_err());
        let two_defaults = vec![
            json!({"siteId": 1, "isDefaultSite": true}),
            json!({"siteId": 2, "isDefaultSite": true}),
        ];
        assert!(select_default_site(&two_defaults).is_err());
    }

    #[test]
    fn report_matching_is_exact_and_rejects_ambiguity() {
        let reports = vec![
            json!({"reportName": "OPD Report", "genReportListId": 1}),
            json!({"reportName": "Other Report", "genReportListId": 2}),
        ];
        assert_eq!(
            find_report(&reports, "opd_report").unwrap()["genReportListId"],
            1
        );
        let ambiguous = vec![
            json!({"reportName": "OPD Report"}),
            json!({"reportName": "OPD Report"}),
        ];
        assert!(find_report(&ambiguous, "OPD Report").is_err());
    }

    #[test]
    fn report_modes_match_the_mis_portal_contract() {
        assert_eq!(report_mode("Standard Report").unwrap(), 1);
        assert_eq!(report_mode("Report Manager").unwrap(), 3);
        assert!(report_mode("Unknown").is_err());
    }

    #[test]
    fn associated_report_selection_requires_a_single_default() {
        let reports = vec![
            json!({"genReportListReportsId": 10, "isDefault": 0}),
            json!({"genReportListReportsId": 11, "isDefault": 1}),
        ];
        assert_eq!(
            value_as_i64(
                select_associated_report(&reports)
                    .unwrap()
                    .get("genReportListReportsId")
                    .unwrap()
            ),
            Some(11)
        );
        assert!(select_associated_report(&[
            json!({"genReportListReportsId": 10, "isDefault": 0}),
            json!({"genReportListReportsId": 11, "isDefault": 0}),
        ])
        .is_err());
    }

    #[test]
    fn filter_mapping_uses_site_defaults_and_normalizes_date_filters() {
        let session = ApiSession {
            employee_id: "00003245".to_string(),
            site_name: "Default Hospital".to_string(),
            hospital_id: 1,
            access_token: "test-token".to_string(),
            generation: 0,
        };
        let mut filters = vec![
            json!({
                "labelName": "Hospital",
                "spParamsName": "SITE",
                "keyField": "HOSPITAL_ID",
                "valueField": "NAME",
                "controlTypeId": 8,
                "isMandatory": true,
                "storedValue": null,
                "storedValueText": null,
                "parameterSelectionData": [
                    {"HOSPITAL_ID": 1, "NAME": "Default Hospital"}
                ]
            }),
            json!({
                "labelName": "FROM_DATE",
                "spParamsName": "FROM_DATE",
                "controlTypeId": 0,
                "isMandatory": true,
                "storedValue": null
            }),
            json!({
                "labelName": "TO_DATE",
                "spParamsName": "TO_DATE",
                "controlTypeId": 0,
                "isMandatory": true,
                "storedValue": null
            }),
        ];
        let configured = HashMap::from([
            ("FromDate".to_string(), "30-Nov-2026".to_string()),
            ("ToDate".to_string(), "30-Nov-2026".to_string()),
        ]);
        let discovered =
            apply_filter_values(&mut filters, &configured, &HashMap::new(), &session, true)
                .unwrap();
        assert_eq!(filters[0]["storedValue"], "1");
        assert_eq!(filters[0]["storedValueText"], "Default Hospital");
        assert_eq!(filters[1]["storedValue"], "2026-11-30T00:00:00.000Z");
        assert_eq!(filters[2]["storedValue"], "2026-11-30T23:59:59.999Z");
        assert_eq!(discovered.names.len(), 3);
    }

    #[test]
    fn empty_api_unknown_config_filters_are_ignored_but_non_empty_values_fail() {
        let session = ApiSession {
            employee_id: "00003245".to_string(),
            site_name: "Default Hospital".to_string(),
            hospital_id: 1,
            access_token: "test-token".to_string(),
            generation: 0,
        };
        let mut metadata = vec![json!({
            "labelName": "Hospital",
            "spParamsName": "SITE",
            "keyField": "HOSPITAL_ID",
            "valueField": "NAME",
            "controlTypeId": 8,
            "isMandatory": false,
            "storedValue": null,
            "storedValueText": null,
            "parameterSelectionData": [
                {"HOSPITAL_ID": 1, "NAME": "Default Hospital"}
            ]
        })];
        let empty_legacy = HashMap::from([
            ("Hospital".to_string(), "Default Hospital".to_string()),
            ("Region".to_string(), String::new()),
            ("Reports".to_string(), String::new()),
        ]);
        assert!(apply_filter_values(
            &mut metadata,
            &empty_legacy,
            &HashMap::new(),
            &session,
            true,
        )
        .is_ok());

        let non_empty_legacy = HashMap::from([
            ("Hospital".to_string(), "Default Hospital".to_string()),
            ("Region".to_string(), "Jeddah".to_string()),
        ]);
        assert!(apply_filter_values(
            &mut metadata,
            &non_empty_legacy,
            &HashMap::new(),
            &session,
            true,
        )
        .unwrap_err()
        .to_string()
        .contains("Region"));
    }

    #[test]
    fn mandatory_api_filters_without_values_fail_before_execution() {
        let session = ApiSession {
            employee_id: "00003245".to_string(),
            site_name: "Default Hospital".to_string(),
            hospital_id: 1,
            access_token: "test-token".to_string(),
            generation: 0,
        };
        let mut filters = vec![json!({
            "labelName": "Department",
            "spParamsName": "DEPARTMENT",
            "controlTypeId": 1,
            "isMandatory": true,
            "storedValue": null
        })];
        assert!(apply_filter_values(
            &mut filters,
            &HashMap::new(),
            &HashMap::new(),
            &session,
            true
        )
        .is_err());
    }

    #[test]
    fn configured_optional_setting_overrides_api_metadata_mandatory_flag() {
        let session = ApiSession {
            employee_id: "00003245".to_string(),
            site_name: "Default Hospital".to_string(),
            hospital_id: 1,
            access_token: "test-token".to_string(),
            generation: 0,
        };
        let mut filters = vec![json!({
            "labelName": "Department",
            "spParamsName": "DEPARTMENT",
            "controlTypeId": 1,
            "isMandatory": true,
            "storedValue": null
        })];
        let settings = HashMap::from([(
            "Department".to_string(),
            FilterSettings {
                mandatory: Some(false),
                default: None,
            },
        )]);
        assert!(
            apply_filter_values(&mut filters, &HashMap::new(), &settings, &session, true).is_ok()
        );
    }

    #[test]
    fn multi_select_filter_values_are_mapped_to_api_ids() {
        let filter = json!({
            "controlTypeId": 2,
            "keyField": "ID",
            "valueField": "NAME",
            "parameterSelectionData": [
                {"ID": 7, "NAME": "Cardiology"},
                {"ID": 8, "NAME": "Neurology"}
            ]
        });
        assert_eq!(
            map_filter_value(&filter, "Cardiology,Neurology", 2),
            Some(("'7','8'".to_string(), "Cardiology,Neurology".to_string()))
        );
    }

    #[test]
    fn report_request_converts_numeric_stored_values_to_strings_without_mutating_source() {
        let source = vec![
            json!({"controlTypeId": 3, "storedValue": 1, "storedValueText": "Doctor", "parameterSelectionData": [{"id": 1}]}),
            json!({"controlTypeId": 8, "storedValue": "1", "storedValueText": "Hospital Name"}),
            json!({"storedValue": null}),
            json!({"storedValue": "2026-12-01T00:00:00.000Z"}),
            json!({"controlTypeId": 6, "storedValue": null, "storedValueText": null}),
            json!({"storedValue": true}),
        ];
        let request = normalize_filters_for_report_request(source.clone());

        assert_eq!(request[0]["storedValue"], "1");
        assert_eq!(request[0]["storedValueText"], "1");
        assert!(request[0]["parameterSelectionData"].is_null());
        assert_eq!(request[1]["storedValue"], "1");
        assert_eq!(request[1]["storedValueText"], "Hospital Name");
        assert!(request[2]["storedValue"].is_null());
        assert_eq!(request[3]["storedValue"], "2026-12-01T00:00:00.000Z");
        assert!(request[4]["storedValue"].is_null());
        assert_eq!(request[4]["storedValueText"], "");
        assert_eq!(request[5]["storedValue"], "true");
        assert_eq!(source[0]["storedValue"], 1);
        assert_eq!(source[0]["parameterSelectionData"][0]["id"], 1);
    }

    #[test]
    fn xlsx_export_preserves_server_column_order_and_leading_zero_strings() {
        let report = ApiReportResult {
            columns: vec![
                json!({"columnName":"NAME","displayName":"Name","displayOrder":2,"displayVisibility":1}),
                json!({"columnName":"SLNO","displayName":"Serial","displayOrder":3,"displayVisibility":1}),
                json!({"columnName":"EMP_ID","displayName":"Employee ID","displayOrder":1,"displayVisibility":1}),
                json!({"columnName":"SLOTS_BOOKED","displayName":"Slots Booked","displayOrder":4,"displayVisibility":1}),
                json!({"columnName":"HIDDEN","displayName":"Hidden","displayOrder":5,"displayVisibility":0}),
            ],
            rows: vec![
                json!({"SLNO":1,"EMP_ID":"00003245","NAME":"Test","SLOTS_BOOKED":7,"HIDDEN":"do not export"}),
                json!({"SLNO":2,"EMP_ID":"00003246","NAME":"Another","SLOTS_BOOKED":13,"HIDDEN":"do not export"}),
            ],
            discovered_filters: DiscoveredReportFilters::default(),
            hospital_name: "Dr. Soliman Fakeeh Hospital- Jeddah".to_string(),
            report_name: "OPD- Average Patients seen No of Schedule".to_string(),
            date_range: "FROM_DATE: 01-Dec-2026, TO_DATE: 01-Dec-2026".to_string(),
            employee_id: "00003245".to_string(),
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.xlsx");
        write_report_xlsx(&report, &path).unwrap();

        let mut workbook = calamine::open_workbook_auto(&path).unwrap();
        let range = workbook.worksheet_range_at(0).unwrap().unwrap();
        let headers = range
            .rows()
            .nth(4)
            .context("Browser-compatible header row is missing")
            .unwrap();
        let rows = range.rows().collect::<Vec<_>>();
        assert_eq!(
            rows[0][0].to_string(),
            "Dr. Soliman Fakeeh Hospital- Jeddah"
        );
        assert_eq!(
            rows[1][0].to_string(),
            "OPD- Average Patients seen No of Schedule"
        );
        assert_eq!(
            rows[2][0].to_string(),
            "FROM_DATE: 01-Dec-2026, TO_DATE: 01-Dec-2026"
        );
        assert_eq!(headers[0].to_string(), "Name");
        assert_eq!(headers[1].to_string(), "S#");
        assert_eq!(headers[2].to_string(), "Employee ID");
        assert_eq!(headers[3].to_string(), "Slots Booked");
        assert_eq!(rows[5][0].to_string(), "Test");
        assert_eq!(rows[5][1].to_string(), "1");
        assert_eq!(rows[5][2].to_string(), "00003245");
        assert_eq!(rows[5][3].to_string(), "7");
        assert_eq!(headers.len(), 4);
        assert!(headers.iter().any(|header| header == "Slots Booked"));
        assert!(rows.last().is_some_and(|row| {
            row.first()
                .is_some_and(|cell| cell.to_string().contains("00003245"))
        }));
    }

    #[test]
    fn xlsx_export_splits_rows_and_repeats_headers_without_reordering_columns() {
        let report = ApiReportResult {
            columns: vec![
                json!({"columnName":"NAME","displayName":"Name","displayVisibility":1}),
                json!({"columnName":"EMP_ID","displayName":"Employee ID","displayVisibility":1}),
            ],
            rows: vec![
                json!({"NAME":"First","EMP_ID":"0001"}),
                json!({"NAME":"Second","EMP_ID":"0002"}),
                json!({"NAME":"Third","EMP_ID":"0003"}),
            ],
            discovered_filters: DiscoveredReportFilters::default(),
            hospital_name: "Hospital".to_string(),
            report_name: "Report".to_string(),
            date_range: "Date range".to_string(),
            employee_id: "0001".to_string(),
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("split.xlsx");
        let options = crate::yasweb::config::XlsxExportConfig {
            split_worksheets: true,
            max_rows_per_sheet: 2,
        };
        write_report_xlsx_with_options(&report, &path, &options).unwrap();

        let mut workbook = calamine::open_workbook_auto(&path).unwrap();
        assert_eq!(workbook.sheet_names(), vec!["MIS_Report", "MIS_Report_2"]);
        let first = workbook.worksheet_range_at(0).unwrap().unwrap();
        let second = workbook.worksheet_range_at(1).unwrap().unwrap();
        assert_eq!(first.rows().nth(4).unwrap()[0].to_string(), "Name");
        assert_eq!(first.rows().nth(4).unwrap()[1].to_string(), "Employee ID");
        assert_eq!(first.rows().nth(5).unwrap()[1].to_string(), "0001");
        assert_eq!(first.rows().nth(6).unwrap()[1].to_string(), "0002");
        assert_eq!(second.rows().nth(4).unwrap()[0].to_string(), "Name");
        assert_eq!(second.rows().nth(5).unwrap()[0].to_string(), "Third");
        assert!(second.rows().next_back().unwrap()[0]
            .to_string()
            .contains("0001"));
    }

    #[test]
    fn csv_export_preserves_server_column_order_and_escapes_csv_values() {
        let report = ApiReportResult {
            columns: vec![
                json!({"columnName":"NAME","displayName":"Patient Name","displayOrder":2,"displayVisibility":1}),
                json!({"columnName":"EMP_ID","displayName":"Employee ID","displayOrder":1,"displayVisibility":1}),
                json!({"columnName":"HIDDEN","displayName":"Hidden","displayVisibility":0}),
            ],
            rows: vec![
                json!({"NAME":"Smith, John","EMP_ID":"00003245","HIDDEN":"not exported"}),
                json!({"NAME":"Line one\nLine two","EMP_ID":"00003246","HIDDEN":"not exported"}),
                json!({"NAME":"He said \"hello\"","EMP_ID":"00003247","HIDDEN":"not exported"}),
            ],
            discovered_filters: DiscoveredReportFilters::default(),
            hospital_name: "Hospital".to_string(),
            report_name: "Report".to_string(),
            date_range: "Date range".to_string(),
            employee_id: "00003245".to_string(),
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.csv");
        write_report_csv(&report, &path).unwrap();

        let contents = std::fs::read_to_string(&path).unwrap();
        assert!(contents.starts_with('\u{feff}'));
        let csv_contents = contents.trim_start_matches('\u{feff}');
        let mut reader = csv::ReaderBuilder::new().from_reader(csv_contents.as_bytes());
        let headers = reader.headers().unwrap().clone();
        assert_eq!(
            headers.iter().collect::<Vec<_>>(),
            vec!["Patient Name", "Employee ID"]
        );
        let records = reader
            .records()
            .collect::<std::result::Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(records.len(), 3);
        assert_eq!(
            records[0].iter().collect::<Vec<_>>(),
            vec!["Smith, John", "00003245"]
        );
        assert_eq!(
            records[1].iter().collect::<Vec<_>>(),
            vec!["Line one\nLine two", "00003246"]
        );
        assert_eq!(
            records[2].iter().collect::<Vec<_>>(),
            vec!["He said \"hello\"", "00003247"]
        );
    }

    #[test]
    fn xlsx_export_uses_one_sheet_when_splitting_is_disabled() {
        let report = ApiReportResult {
            columns: vec![json!({"columnName":"NAME","displayName":"Name","displayVisibility":1})],
            rows: vec![json!({"NAME":"one"}), json!({"NAME":"two"})],
            discovered_filters: DiscoveredReportFilters::default(),
            hospital_name: "Hospital".to_string(),
            report_name: "Report".to_string(),
            date_range: "Date range".to_string(),
            employee_id: "0001".to_string(),
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("no-split.xlsx");
        let options = crate::yasweb::config::XlsxExportConfig {
            split_worksheets: false,
            max_rows_per_sheet: 1,
        };
        write_report_xlsx_with_options(&report, &path, &options).unwrap();
        let workbook = calamine::open_workbook_auto(&path).unwrap();
        assert_eq!(workbook.sheet_names(), vec!["MIS_Report"]);
    }

    #[test]
    fn api_date_values_are_normalized_to_iso_utc() {
        let date = Date::new(2026, 11, 30).unwrap();
        let start = local_naive_datetime_to_utc(date.at(0, 0, 0, 0));
        let end = local_naive_datetime_to_utc(date.at(23, 59, 59, 999_000_000));
        assert_eq!(normalize_api_date("FROM_DATE", "30-Nov-2026"), start);
        assert_eq!(normalize_api_date("TO_DATE", "30-Nov-2026"), end);
    }

    #[test]
    fn api_end_date_normalizes_legacy_235900_to_inclusive_end_of_day() {
        let date = Date::new(2026, 12, 1).unwrap();
        let legacy_local = date.at(23, 59, 0, 0);
        let legacy_utc = local_naive_datetime_to_utc(legacy_local);
        let expected = local_naive_datetime_to_utc(date.at(23, 59, 59, 999_000_000));

        assert_eq!(normalize_api_date("To Date", &legacy_utc), expected);
    }
}
