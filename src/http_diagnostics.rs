//! Bounded, redacted HTTP exchange diagnostics shared by the application processes.

use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::sync::{Mutex, OnceLock};

const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;
static LOG_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

/// Append one sanitized HTTP exchange event to the owning executable's API log.
///
/// Callers should invoke this function from a blocking task because it performs
/// synchronous file I/O. Request and response bodies are recursively redacted
/// before they are written; non-JSON bodies are omitted rather than persisted raw.
pub fn write_http_exchange_log(app_name: &str, mut event: Value) -> Result<()> {
    let safe_name = app_name
        .chars()
        .filter(|character| {
            character.is_ascii_alphanumeric() || *character == '_' || *character == '-'
        })
        .collect::<String>();
    anyhow::ensure!(!safe_name.is_empty(), "HTTP diagnostics app name is empty");

    // Compare response structure, not values or collection sizes. New fields in
    // any object (including an object inside an array) trigger one full sample.
    let response_schema = event.get("response_body").and_then(response_schema_fingerprint);
    redact_event(&mut event);
    if let Some(object) = event.as_object_mut() {
        object.insert("timestamp_utc".to_string(), Value::String(jiff::Timestamp::now().to_string()));
        object.insert("app_name".to_string(), Value::String(safe_name.clone()));
        object.insert("build_commit".to_string(), Value::String(crate::utils::build_metadata().commit_sha.to_string()));
        object.insert("session_id".to_string(), Value::String(crate::utils::process_session_id().to_string()));
        object.insert("process_id".to_string(), serde_json::json!(std::process::id()));
    }

    let _guard = LOG_LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .map_err(|_| anyhow::anyhow!("HTTP diagnostics log lock was poisoned"))?;
    let directory = crate::utils::executable_dir()?;
    let log_directory = directory.join("logs");
    std::fs::create_dir_all(&log_directory)
        .with_context(|| format!("Could not create {}", log_directory.display()))?;

    if let Some((fingerprint, response_bytes)) = response_schema {
        let object = event.as_object_mut().context("HTTP diagnostic event must be a JSON object")?;
        let method = object.get("method").and_then(Value::as_str).unwrap_or("UNKNOWN");
        let endpoint = object.get("endpoint").and_then(Value::as_str).unwrap_or("/");
        let key = format!("{safe_name}|{}|{}", method.to_ascii_uppercase(), endpoint);
        let schema_path = log_directory.join("http-response-schemas.json");
        let mut schemas: BTreeMap<String, String> = std::fs::read_to_string(&schema_path)
            .ok().and_then(|contents| serde_json::from_str(&contents).ok()).unwrap_or_default();
        let changed = schemas.get(&key) != Some(&fingerprint);
        if changed {
            schemas.insert(key, fingerprint.clone());
            std::fs::write(&schema_path, serde_json::to_vec_pretty(&schemas)?)
                .with_context(|| format!("Could not update {}", schema_path.display()))?;
        } else {
            object.insert("response_body".to_string(), serde_json::json!({
                "omitted": true, "reason": "response_schema_unchanged", "bytes": response_bytes
            }));
        }
        object.insert("response_schema_changed".to_string(), Value::Bool(changed));
        object.insert("response_schema_fingerprint".to_string(), Value::String(fingerprint));
    }

    let path = log_directory.join(format!("{safe_name}_api.log"));
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(&path)
        .with_context(|| format!("Could not open {}", path.display()))?;
    if file.metadata()?.len() == 0 {
        file.write_all(crate::utils::log_metadata_header(&format!("{safe_name}_api")).as_bytes())?;
    }
    serde_json::to_writer(&mut file, &event).context("Could not serialize HTTP diagnostic event")?;
    file.write_all(b"\n")?;
    Ok(())
}

fn response_schema_fingerprint(body: &Value) -> Option<(String, usize)> {
    let parsed = match body {
        Value::String(raw) => serde_json::from_str::<Value>(raw).ok()?,
        value => value.clone(),
    };
    if parsed.is_null() || parsed.get("omitted").and_then(Value::as_bool) == Some(true)
        || parsed.get("truncated").and_then(Value::as_bool) == Some(true) { return None; }
    let bytes = serde_json::to_vec(&parsed).ok()?.len();
    let serialized = serde_json::to_vec(&schema_shape(&parsed)).ok()?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    serialized.hash(&mut hasher);
    Some((format!("{:016x}", hasher.finish()), bytes))
}

fn schema_shape(value: &Value) -> Value {
    match value {
        Value::Object(object) => {
            let mut fields = serde_json::Map::new();
            for (key, child) in object { fields.insert(key.clone(), schema_shape(child)); }
            serde_json::json!({"kind":"object","fields":fields})
        }
        Value::Array(items) => {
            let mut schema: Option<Value> = None;
            for item in items {
                let next = schema_shape(item);
                schema = Some(match schema { Some(previous) => merge_schema_shapes(previous, next), None => next });
            }
            serde_json::json!({"kind":"array","items":schema.unwrap_or_else(|| serde_json::json!({"kind":"empty"}))})
        }
        Value::String(_) => serde_json::json!({"kind":"string"}),
        Value::Number(_) => serde_json::json!({"kind":"number"}),
        Value::Bool(_) => serde_json::json!({"kind":"boolean"}),
        Value::Null => serde_json::json!({"kind":"null"}),
    }
}

fn merge_schema_shapes(mut left: Value, right: Value) -> Value {
    let left_kind = left.get("kind").and_then(Value::as_str).unwrap_or("");
    let right_kind = right.get("kind").and_then(Value::as_str).unwrap_or("");
    if left_kind == right_kind && left_kind == "object" {
        if let (Some(left_fields), Some(right_fields)) = (
            left.get_mut("fields").and_then(Value::as_object_mut),
            right.get("fields").and_then(Value::as_object),
        ) {
            for (key, value) in right_fields {
                if let Some(existing) = left_fields.remove(key) {
                    left_fields.insert(key.clone(), merge_schema_shapes(existing, value.clone()));
                } else { left_fields.insert(key.clone(), value.clone()); }
            }
        }
        return left;
    }
    if left_kind == right_kind && left_kind == "array" {
        let previous = left.get("items").cloned().unwrap_or(Value::Null);
        let incoming = right.get("items").cloned().unwrap_or(Value::Null);
        if let Some(object) = left.as_object_mut() {
            object.insert("items".to_string(), merge_schema_shapes(previous, incoming));
        }
        return left;
    }
    if left == right { return left; }
    let mut variants = vec![left, right];
    variants.sort_by_key(|value| serde_json::to_string(value).unwrap_or_default());
    variants.dedup();
    serde_json::json!({"kind":"union","variants":variants})
}

fn sensitive_key(key: &str) -> bool {
    let normalized = key.to_ascii_lowercase().replace(['-', '_'], "");
    if normalized == "code" || normalized == "oauthcode" {
        return true;
    }
    [
        "authorization",
        "signedurl",
        "downloadurl",
        "presigned",
        "accesstoken",
        "refreshtoken",
        "idtoken",
        "token",
        "password",
        "passwd",
        "secret",
        "apikey",
        "cookie",
        "setcookie",
        "email",
        "phone",
        "mobile",
        "firstname",
        "lastname",
        "displayname",
        "fullname",
        "agentname",
        "patientname",
        "cognitousername",
        "adusername",
        "username",
        "userid",
        "contactid",
        "patientid",
        "uhid",
        "dateofbirth",
        "birthdate",
        "address",
    ]
    .iter()
    .any(|needle| normalized.contains(needle))
}

fn sanitize_endpoint(endpoint: &str) -> String {
    let without_query = endpoint.split('?').next().unwrap_or(endpoint);
    let path = if let Some((_, after_scheme)) = without_query.split_once("://") {
        after_scheme
            .find('/')
            .map(|index| &after_scheme[index..])
            .unwrap_or("/")
    } else {
        without_query
    };
    let mut segments = path.split('/').map(str::to_string).collect::<Vec<_>>();
    for index in 1..segments.len() {
        let previous = segments[index - 1].to_ascii_lowercase();
        let current = segments[index].to_ascii_lowercase();
        if [
            "users",
            "user",
            "agent-profile",
            "agent-profiles",
            "contacts",
            "identities",
            "teams",
            "team",
            "sites",
            "site",
            "skill-profile",
            "multimedia-profile",
            "contact-service-queue",
            "queue",
            "assignment-rules",
            "forms",
            "tickets",
            "ticket",
            "leads",
            "lead",
            "call-log",
            "calls",
            "call",
            "organization",
            "organizations",
            "scim",
        ]
        .contains(&previous.as_str())
            && ![
                "bulk",
                "me",
                "search",
                "count",
                "status",
                "create",
                "update",
                "licenses",
                "license",
                "assign",
                "activate",
                "deactivate",
                "suspend",
                "clear",
                "events",
                "report",
                "details",
                "detail",
            ]
            .contains(&current.as_str())
        {
            segments[index] = "{id}".to_string();
        }
    }
    segments.join("/")
}

fn redact_value(value: &mut Value) {
    match value {
        Value::Object(object) => {
            let user_like = object.keys().any(|key| {
                let normalized = key.to_ascii_lowercase().replace(['-', '_'], "");
                [
                    "email",
                    "phone",
                    "firstname",
                    "lastname",
                    "displayname",
                    "username",
                    "cognitousername",
                ]
                .iter()
                .any(|needle| normalized.contains(needle))
            });
            for (key, child) in object.iter_mut() {
                if sensitive_key(key) || (user_like && key.eq_ignore_ascii_case("id")) {
                    if !child.is_null() {
                        *child = Value::String("[REDACTED]".to_string());
                    }
                } else {
                    redact_value(child);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                redact_value(item);
            }
        }
        _ => {}
    }
}

fn redact_event(event: &mut Value) {
    let Some(object) = event.as_object_mut() else {
        return;
    };
    if let Some(Value::String(endpoint)) = object.get_mut("endpoint") {
        *endpoint = sanitize_endpoint(endpoint);
    }
    for key in ["request_body", "response_body"] {
        if let Some(body) = object.get_mut(key) {
            if body.is_null() {
                continue;
            }
            if let Value::String(raw) = body {
                let Ok(parsed) = serde_json::from_str::<Value>(raw) else {
                    let bytes = raw.len();
                    *body = serde_json::json!({
                        "omitted": true,
                        "reason": "non_json_body",
                        "bytes": bytes
                    });
                    continue;
                };
                *body = parsed;
            }
            redact_value(body);
            let serialized = serde_json::to_vec(body).unwrap_or_default();
            if serialized.len() > MAX_BODY_BYTES {
                let preview = String::from_utf8_lossy(&serialized[..MAX_BODY_BYTES]).to_string();
                *body = serde_json::json!({
                    "truncated": true,
                    "original_bytes": serialized.len(),
                    "redacted_preview": preview
                });
            }
        }
    }
    for (key, value) in object.iter_mut() {
        if key != "request_body" && key != "response_body" {
            if sensitive_key(key) {
                *value = Value::String("[REDACTED]".to_string());
            } else {
                redact_value(value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_exchange_log_redacts_credentials_and_personal_fields() {
        let mut event = serde_json::json!({
            "method": "POST",
            "endpoint": "/v1/users",
            "request_body": {
                "email": "person@example.invalid",
                "first_name": "Private",
                "authorization": "Bearer secret",
                "display_name": "Private Person",
                "enabled": false
            },
            "response_body": {
                "id": "user-123",
                "status": "disabled"
            }
        });
        redact_event(&mut event);
        assert_eq!(event["request_body"]["email"], "[REDACTED]");
        assert_eq!(event["request_body"]["first_name"], "[REDACTED]");
        assert_eq!(event["request_body"]["authorization"], "[REDACTED]");
        assert_eq!(event["request_body"]["enabled"], false);
        assert_eq!(event["response_body"]["id"], "user-123");
    }

    #[test]
    fn endpoint_sanitization_preserves_static_user_actions_and_redacts_resource_ids() {
        assert_eq!(sanitize_endpoint("/api/webex/users/create"), "/api/webex/users/create");
        assert_eq!(sanitize_endpoint("/api/webex/users/licenses"), "/api/webex/users/licenses");
        assert_eq!(sanitize_endpoint("/organization/org-123/user/user-456"), "/organization/{id}/user/{id}");
    }

    #[test]
    fn http_exchange_log_redacts_user_ids_and_dynamic_endpoint_segments() {
        let mut event = serde_json::json!({
            "endpoint": "https://crm.example.invalid/medi-crm/vault/v1/users/user-123?token=secret",
            "response_body": {
                "id": "user-123",
                "email": "person@example.invalid",
                "active": false
            }
        });
        redact_event(&mut event);
        assert!(event["endpoint"].as_str().unwrap().ends_with("/users/{id}"));
        assert_eq!(event["response_body"]["id"], "[REDACTED]");
        assert_eq!(event["response_body"]["active"], false);
    }

    #[test]
    fn response_schema_ignores_values_and_array_counts_but_detects_new_fields() {
        let first = serde_json::json!({"count":1,"items":[{"id":"one","name":"A","team":{"id":"t1"}}]});
        let same = serde_json::json!({"count":2,"items":[{"id":"two","name":"B","team":{"id":"t2"}},{"id":"three","name":"C","team":{"id":"t3"}}]});
        let changed = serde_json::json!({"count":2,"items":[{"id":"two","name":"B","email":"private","team":{"id":"t2"}}]});
        let first_hash = response_schema_fingerprint(&first).unwrap().0;
        assert_eq!(first_hash, response_schema_fingerprint(&same).unwrap().0);
        assert_ne!(first_hash, response_schema_fingerprint(&changed).unwrap().0);
    }

    #[test]
    fn http_exchange_log_omits_non_json_body_and_caps_large_json_body() {
        let mut event = serde_json::json!({
            "request_body": "not-json-secret",
            "response_body": {"data": "x".repeat(MAX_BODY_BYTES + 10)}
        });
        redact_event(&mut event);
        assert_eq!(event["request_body"]["reason"], "non_json_body");
        assert_eq!(event["response_body"]["truncated"], true);
        assert!(
            event["response_body"]["redacted_preview"]
                .as_str()
                .unwrap()
                .len()
                <= MAX_BODY_BYTES
        );
    }
}
