//! Shared redaction and formatting helpers for maximum-detail Yasweb diagnostics.
//!
//! Diagnostic logs intentionally retain request/response payload structure, but credential-like
//! fields are redacted before serialization. Report payloads can still contain sensitive business
//! or patient information; keep diagnostic bundles local and share them only after review.

use reqwest::header::HeaderMap;
use serde_json::{Map, Value};

const REDACTED: &str = "[REDACTED]";

fn is_sensitive_key(key: &str) -> bool {
    let normalized = key
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect::<String>();

    [
        "password",
        "passwd",
        "token",
        "authorization",
        "cookie",
        "secret",
        "apikey",
        "sessionid",
        "privatekey",
        "headerstext",
    ]
    .iter()
    .any(|needle| normalized.contains(needle))
}

/// Recursively redacts credentials from JSON while preserving all other fields and structure.
pub fn redact_json(value: &Value) -> Value {
    match value {
        Value::Object(object) => {
            let mut redacted = Map::with_capacity(object.len());
            for (key, value) in object {
                let normalized_key = key
                    .chars()
                    .filter(|character| character.is_ascii_alphanumeric())
                    .flat_map(char::to_lowercase)
                    .collect::<String>();
                let safe_value = if is_sensitive_key(key) {
                    Value::String(REDACTED.to_string())
                } else if normalized_key == "postdata" {
                    match value.as_str().and_then(|body| serde_json::from_str::<Value>(body).ok()) {
                        Some(body) => Value::String(
                            serde_json::to_string(&redact_json(&body))
                                .unwrap_or_else(|_| "[JSON BODY COULD NOT BE FORMATTED]".to_string()),
                        ),
                        None if value.is_string() => Value::String(format!(
                            "[NON-JSON REQUEST BODY OMITTED; {} chars]",
                            value.as_str().map_or(0, str::len)
                        )),
                        _ => redact_json(value),
                    }
                } else {
                    redact_json(value)
                };
                redacted.insert(key.clone(), safe_value);
            }
            Value::Object(redacted)
        }
        Value::Array(values) => Value::Array(values.iter().map(redact_json).collect()),
        _ => value.clone(),
    }
}

/// Converts headers to a JSON object, preserving names while redacting credential values.
pub fn redact_headers(headers: &HeaderMap) -> Value {
    let mut values = Map::with_capacity(headers.len());
    for (name, value) in headers {
        let key = name.as_str().to_string();
        let safe_value = if is_sensitive_key(&key) {
            REDACTED.to_string()
        } else {
            value
                .to_str()
                .map(str::to_owned)
                .unwrap_or_else(|_| "[NON_UTF8_HEADER_VALUE]".to_string())
        };
        values.insert(key, Value::String(safe_value));
    }
    Value::Object(values)
}

/// Formats a body for TRACE logging. JSON is recursively redacted; binary data is summarized.
pub fn format_body(body: &[u8], encrypted: bool) -> String {
    if encrypted {
        return format!("[ENCRYPTED BODY OMITTED; {} bytes]", body.len());
    }

    if let Ok(value) = serde_json::from_slice::<Value>(body) {
        return serde_json::to_string_pretty(&redact_json(&value))
            .unwrap_or_else(|_| "[JSON BODY COULD NOT BE FORMATTED]".to_string());
    }

    match std::str::from_utf8(body) {
        Ok(text) => text.to_string(),
        Err(_) => format!("[BINARY BODY OMITTED; {} bytes]", body.len()),
    }
}

/// Redacts credential-like query parameter values without removing useful parameter names.
pub fn redact_url(url: &reqwest::Url) -> String {
    let mut safe = url.clone();
    let pairs = url
        .query_pairs()
        .map(|(key, value)| {
            let value = if is_sensitive_key(&key) {
                REDACTED.to_string()
            } else {
                value.into_owned()
            };
            (key.into_owned(), value)
        })
        .collect::<Vec<_>>();
    if url.query().is_some() {
        safe.set_query(None);
        safe.query_pairs_mut().extend_pairs(pairs);
    }
    safe.to_string()
}

#[cfg(test)]
mod tests {
    use super::{format_body, redact_headers, redact_json, redact_url};
    use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, COOKIE};
    use serde_json::json;

    #[test]
    fn recursively_redacts_credentials_but_preserves_diagnostic_payload() {
        let input = json!({
            "userId": "employee-1",
            "tokenData": {
                "accessToken": "access-secret",
                "refreshToken": "refresh-secret"
            },
            "filters": [{"name": "Hospital", "value": "Site A"}]
        });
        let actual = redact_json(&input);
        assert_eq!(actual["userId"], "employee-1");
        assert_eq!(actual["tokenData"], "[REDACTED]");
        assert_eq!(actual["filters"][0]["value"], "Site A");
        let serialized = actual.to_string();
        assert!(!serialized.contains("access-secret"));
        assert!(!serialized.contains("refresh-secret"));
    }

    #[test]
    fn redacts_credentials_inside_browser_post_data_strings() {
        let event = json!({
            "postData": r#"{\"userId\":\"employee-1\",\"password\":\"plain-secret\"}"#,
            "headersText": "Authorization: Bearer plain-secret"
        });
        let actual = redact_json(&event);
        assert!(!actual.to_string().contains("plain-secret"));
        assert!(actual["postData"].as_str().unwrap().contains("employee-1"));
        assert_eq!(actual["headersText"], "[REDACTED]");
    }

    #[test]
    fn redacts_authorization_and_cookie_header_values() {
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, HeaderValue::from_static("Bearer secret"));
        headers.insert(COOKIE, HeaderValue::from_static("sid=secret"));
        headers.insert("x-tenant-id", HeaderValue::from_static("TENANT"));
        let actual = redact_headers(&headers);
        assert_eq!(actual["authorization"], "[REDACTED]");
        assert_eq!(actual["cookie"], "[REDACTED]");
        assert_eq!(actual["x-tenant-id"], "TENANT");
    }

    #[test]
    fn formats_json_bodies_with_credential_redaction() {
        let body = br#"{"accessToken":"secret","reportId":42}"#;
        let formatted = format_body(body, false);
        assert!(!formatted.contains("secret"));
        assert!(formatted.contains("42"));
    }

    #[test]
    fn never_writes_encrypted_login_payload() {
        assert_eq!(
            format_body(b"encrypted-secret", true),
            "[ENCRYPTED BODY OMITTED; 16 bytes]"
        );
    }

    #[test]
    fn redacts_sensitive_query_values() {
        let url = reqwest::Url::parse(
            "https://example.test/report?tenant=public&access_token=private",
        )
        .unwrap();
        let actual = redact_url(&url);
        assert!(actual.contains("tenant=public"));
        assert!(!actual.contains("private"));
        assert!(actual.contains("%5BREDACTED%5D"));
    }
}
