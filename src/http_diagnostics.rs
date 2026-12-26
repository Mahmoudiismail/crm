//! Bounded, redacted HTTP exchange diagnostics shared by the application processes.

use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use fs2::FileExt;

const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;
static SCHEMA_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static LOG_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

/// Acquire an operating-system lock shared by every process writing diagnostics
/// into the same log directory. The returned file handle keeps the lock alive.
fn acquire_diagnostics_file_lock(log_directory: &Path) -> Result<std::fs::File> {
    let lock_path = log_directory.join(".http-diagnostics.lock");
    let lock_file = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .with_context(|| format!("Could not open diagnostics lock {}", lock_path.display()))?;
    FileExt::lock_exclusive(&lock_file)
        .with_context(|| format!("Could not acquire diagnostics lock {}", lock_path.display()))?;
    Ok(lock_file)
}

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

    let directory = crate::utils::executable_dir()?;
    let log_directory = directory.join("logs");
    std::fs::create_dir_all(&log_directory)
        .with_context(|| format!("Could not create {}", log_directory.display()))?;

    // Schema bookkeeping has its own short critical section. Large response
    // redaction and serialization must not block unrelated API log writers.
    let response_body_has_empty_array = event
        .get("response_body")
        .is_some_and(contains_empty_array_schema);

    if let Some(fingerprint) = event
        .get("response_body")
        .filter(|_| !response_body_has_empty_array)
        .and_then(response_schema_fingerprint)
    {
        let object = event
            .as_object_mut()
            .context("HTTP diagnostic event must be a JSON object")?;
        let method = object
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("UNKNOWN")
            .to_ascii_uppercase();
        let endpoint = object
            .get("endpoint")
            .and_then(Value::as_str)
            .map(sanitize_endpoint)
            .unwrap_or_else(|| "/".to_string());
        object.insert("endpoint".to_string(), Value::String(endpoint.clone()));
        let key = format!("{safe_name}|{method}|{endpoint}");
        let schema_path = log_directory.join("http-response-schemas.json");

        let changed = {
            let _guard = SCHEMA_LOCK
                .get_or_init(|| Mutex::new(()))
                .lock()
                .map_err(|_| anyhow::anyhow!("HTTP schema diagnostics lock was poisoned"))?;
            let _process_guard = acquire_diagnostics_file_lock(&log_directory)?;
            let mut schemas: BTreeMap<String, BTreeSet<String>> =
                std::fs::read_to_string(&schema_path)
                    .ok()
                    .and_then(|contents| serde_json::from_str(&contents).ok())
                    .unwrap_or_default();
            let changed = register_response_schema(&mut schemas, key, fingerprint.clone());
            if changed {
                let serialized = serde_json::to_string_pretty(&schemas)?;
                crate::utils::atomic_write(&schema_path, &serialized)
                    .with_context(|| format!("Could not update {}", schema_path.display()))?;
            }
            changed
        };

        if !changed {
            object.insert(
                "response_body".to_string(),
                serde_json::json!({
                    "omitted": true,
                    "reason": "response_schema_unchanged"
                }),
            );
        }
        object.insert("response_schema_changed".to_string(), Value::Bool(changed));
        object.insert(
            "response_schema_fingerprint".to_string(),
            Value::String(fingerprint),
        );
    }

    if response_body_has_empty_array {
        if let Some(object) = event.as_object_mut() {
            object.insert(
                "response_body".to_string(),
                serde_json::json!({
                    "omitted": true,
                    "reason": "response_schema_incomplete"
                }),
            );
            object.insert("response_schema_changed".to_string(), Value::Bool(false));
            object.insert("response_schema_pending".to_string(), Value::Bool(true));
        }
    }

    // Redaction is intentionally outside the append lock: large, changed
    // responses can be processed concurrently instead of serializing all
    // callers behind one global critical section.
    redact_event(&mut event);
    if let Some(object) = event.as_object_mut() {
        object.insert(
            "timestamp_utc".to_string(),
            Value::String(jiff::Timestamp::now().to_string()),
        );
        object.insert("app_name".to_string(), Value::String(safe_name.clone()));
        object.insert(
            "build_commit".to_string(),
            Value::String(crate::utils::build_metadata().commit_sha.to_string()),
        );
        object.insert(
            "session_id".to_string(),
            Value::String(crate::utils::process_session_id().to_string()),
        );
        object.insert(
            "process_id".to_string(),
            serde_json::json!(std::process::id()),
        );
    }

    let _guard = LOG_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .map_err(|_| anyhow::anyhow!("HTTP diagnostics log lock was poisoned"))?;
    let _process_guard = acquire_diagnostics_file_lock(&log_directory)?;
    let path = log_directory.join(format!("{safe_name}_api.log"));
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .with_context(|| format!("Could not open {}", path.display()))?;
    if file.metadata()?.len() == 0 {
        file.write_all(crate::utils::log_metadata_header(&format!("{safe_name}_api")).as_bytes())?;
    }
    serde_json::to_writer(&mut file, &event)
        .context("Could not serialize HTTP diagnostic event")?;
    file.write_all(b"\n")?;
    Ok(())
}

fn register_response_schema(
    schemas: &mut BTreeMap<String, BTreeSet<String>>,
    endpoint_key: String,
    fingerprint: String,
) -> bool {
    schemas.entry(endpoint_key).or_default().insert(fingerprint)
}

fn response_schema_fingerprint(body: &Value) -> Option<String> {
    if contains_empty_array_schema(body) {
        return None;
    }

    fn fingerprint(value: &Value) -> Option<String> {
        if value.is_null()
            || (value.get("omitted").and_then(Value::as_bool) == Some(true)
                && value.get("reason").is_some())
            || (value.get("truncated").and_then(Value::as_bool) == Some(true)
                && value.get("original_bytes").is_some())
        {
            return None;
        }
        let serialized = serde_json::to_vec(&schema_shape(value)).ok()?;
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        serialized.hash(&mut hasher);
        Some(format!("{:016x}", hasher.finish()))
    }

    match body {
        Value::String(raw) => {
            let parsed = serde_json::from_str::<Value>(raw).ok()?;
            fingerprint(&parsed)
        }
        value => fingerprint(value),
    }
}

fn contains_empty_array_schema(value: &Value) -> bool {
    match value {
        Value::String(raw) => serde_json::from_str::<Value>(raw)
            .ok()
            .is_some_and(|parsed| contains_empty_collection_array(&parsed)),
        value => contains_empty_collection_array(value),
    }
}

fn contains_empty_collection_array(value: &Value) -> bool {
    const COLLECTION_KEYS: &[&str] = &["data", "items", "records", "results", "content", "values"];

    match value {
        Value::Array(items) => items.is_empty(),
        Value::Object(object) => object.iter().any(|(key, child)| {
            (COLLECTION_KEYS.contains(&key.as_str()) && child.as_array().is_some_and(Vec::is_empty))
                || (child.is_object() && contains_empty_collection_array(child))
        }),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => false,
    }
}

fn merge_schema_shapes(mut shapes: Vec<Value>) -> Value {
    shapes.sort_by_key(|shape| serde_json::to_string(shape).unwrap_or_default());
    shapes.dedup();
    if shapes.is_empty() {
        return serde_json::json!({"kind": "unknown"});
    }
    if shapes
        .iter()
        .all(|shape| shape.get("kind").and_then(Value::as_str) == Some("object"))
    {
        let mut merged_fields: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        for shape in shapes {
            if let Some(fields) = shape.get("fields").and_then(Value::as_object) {
                for (key, value) in fields {
                    merged_fields
                        .entry(key.clone())
                        .or_default()
                        .push(value.clone());
                }
            }
        }
        let fields = merged_fields
            .into_iter()
            .map(|(key, values)| (key, merge_schema_shapes(values)))
            .collect::<serde_json::Map<_, _>>();
        return serde_json::json!({"kind": "object", "fields": fields});
    }
    if shapes.len() == 1 {
        return shapes.pop().expect("one schema shape remains");
    }
    serde_json::json!({"kind": "union", "variants": shapes})
}

fn schema_shape(value: &Value) -> Value {
    match value {
        Value::Object(object) => {
            let mut fields = serde_json::Map::new();
            for (key, child) in object {
                // Null values do not describe a field's type. Treat a field
                // reported as null or omitted on a particular record as
                // optional rather than creating another response schema.
                if !child.is_null() {
                    fields.insert(key.clone(), schema_shape(child));
                }
            }
            serde_json::json!({"kind": "object", "fields": fields})
        }
        Value::Array(items) => {
            // Merge record shapes so optional fields that are absent or null
            // on individual records do not create a new schema variant.
            let item_shapes = items.iter().map(schema_shape).collect::<Vec<_>>();
            serde_json::json!({
                "kind": "array",
                "items": merge_schema_shapes(item_shapes)
            })
        }
        Value::String(_) => serde_json::json!({"kind": "string"}),
        Value::Number(_) => serde_json::json!({"kind": "number"}),
        Value::Bool(_) => serde_json::json!({"kind": "boolean"}),
        Value::Null => serde_json::json!({"kind": "null"}),
    }
}

fn sensitive_key(key: &str) -> bool {
    let normalized = key
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .map(|character| character.to_ascii_lowercase())
        .collect::<String>();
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
        "dob",
        "birthyear",
        "yearofbirth",
        "patientdob",
        "patientbirthdate",
        "mrn",
        "mrno",
        "medicalrecordno",
        "medicalrecordnumber",
        "medicalrecordid",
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

fn patient_context_key(key: &str) -> bool {
    let normalized = key
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .map(|character| character.to_ascii_lowercase())
        .collect::<String>();
    [
        "mrn",
        "mrno",
        "medicalrecordno",
        "medicalrecordnumber",
        "medicalrecordid",
        "patientid",
        "uhid",
        "patientname",
        "patientdob",
        "dateofbirth",
        "birthdate",
        "dob",
    ]
    .iter()
    .any(|needle| normalized.contains(needle))
}

fn redact_value(value: &mut Value) {
    redact_value_in_context(value, false);
}

fn redact_value_in_context(value: &mut Value, inherited_patient_context: bool) {
    match value {
        Value::Object(object) => {
            let patient_context =
                inherited_patient_context || object.keys().any(|key| patient_context_key(key));
            let user_like = object.keys().any(|key| {
                let normalized = key
                    .chars()
                    .filter(|character| character.is_ascii_alphanumeric())
                    .map(|character| character.to_ascii_lowercase())
                    .collect::<String>();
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
                let generic_patient_field = patient_context
                    && (key.eq_ignore_ascii_case("name") || key.eq_ignore_ascii_case("id"));
                if sensitive_key(key)
                    || generic_patient_field
                    || (user_like && key.eq_ignore_ascii_case("id"))
                {
                    if !child.is_null() {
                        *child = Value::String("[REDACTED]".to_string());
                    }
                } else {
                    redact_value_in_context(child, patient_context);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                redact_value_in_context(item, inherited_patient_context);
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
    fn diagnostics_file_lock_is_exclusive_across_independent_file_handles() {
        let directory = tempfile::tempdir().unwrap();
        let first = acquire_diagnostics_file_lock(directory.path()).unwrap();
        let lock_path = directory.path().join(".http-diagnostics.lock");
        let second = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&lock_path)
            .unwrap();

        assert!(FileExt::try_lock_exclusive(&second).is_err());
        drop(first);
        FileExt::try_lock_exclusive(&second).unwrap();
        FileExt::unlock(&second).unwrap();
    }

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
    fn redacts_generic_name_and_id_inside_patient_context_only() {
        let mut event = serde_json::json!({
            "response_body": {
                "patient": {
                    "MRN": "MR-123",
                    "name": "Private Patient",
                    "id": "patient-123",
                    "related": [{"name": "Private Related Name", "id": "related-123"}]
                },
                "team": {"name": "Support Team", "id": "team-123"}
            }
        });
        redact_event(&mut event);
        assert_eq!(event["response_body"]["patient"]["name"], "[REDACTED]");
        assert_eq!(event["response_body"]["patient"]["id"], "[REDACTED]");
        assert_eq!(
            event["response_body"]["patient"]["related"][0]["name"],
            "[REDACTED]"
        );
        assert_eq!(
            event["response_body"]["patient"]["related"][0]["id"],
            "[REDACTED]"
        );
        assert_eq!(event["response_body"]["team"]["name"], "Support Team");
        assert_eq!(event["response_body"]["team"]["id"], "team-123");
    }

    #[test]
    fn http_exchange_log_redacts_medical_record_identifiers_and_birth_details() {
        let mut event = serde_json::json!({
            "request_body": {
                "MRNO": "MR-12345",
                "mr_no": "MR-67890",
                "medical_record_number": "MR-24680",
                "Medical Record Number": "MR-11223",
                "MRN": "MR-13579",
                "DOB": "1980-01-02",
                "birth_year": 1980,
                "patient": {
                    "date_of_birth": "1980-01-02",
                    "records": [{"medicalRecordId": "record-123", "status": "active"}]
                }
            },
            "response_body": {
                "data": [{"mrn": "MR-99999", "dob": "1990-03-04", "count": 1}]
            }
        });
        redact_event(&mut event);

        for key in [
            "MRNO",
            "mr_no",
            "medical_record_number",
            "Medical Record Number",
            "MRN",
            "DOB",
            "birth_year",
        ] {
            assert_eq!(event["request_body"][key], "[REDACTED]", "field {key}");
        }
        assert_eq!(
            event["request_body"]["patient"]["date_of_birth"],
            "[REDACTED]"
        );
        assert_eq!(
            event["request_body"]["patient"]["records"][0]["medicalRecordId"],
            "[REDACTED]"
        );
        assert_eq!(event["response_body"]["data"][0]["mrn"], "[REDACTED]");
        assert_eq!(event["response_body"]["data"][0]["dob"], "[REDACTED]");
        assert_eq!(event["response_body"]["data"][0]["count"], 1);
    }

    #[test]
    fn endpoint_sanitization_preserves_static_user_actions_and_redacts_resource_ids() {
        assert_eq!(
            sanitize_endpoint("/api/webex/users/create"),
            "/api/webex/users/create"
        );
        assert_eq!(
            sanitize_endpoint("/api/webex/users/licenses"),
            "/api/webex/users/licenses"
        );
        assert_eq!(
            sanitize_endpoint("/organization/org-123/user/user-456"),
            "/organization/{id}/user/{id}"
        );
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
    fn known_response_schema_variants_are_not_logged_again_when_they_recur() {
        let mut schemas = BTreeMap::new();
        assert!(register_response_schema(
            &mut schemas,
            "GET|/users".to_string(),
            "shape-a".to_string()
        ));
        assert!(register_response_schema(
            &mut schemas,
            "GET|/users".to_string(),
            "shape-b".to_string()
        ));
        assert!(!register_response_schema(
            &mut schemas,
            "GET|/users".to_string(),
            "shape-a".to_string()
        ));
        assert_eq!(schemas["GET|/users"].len(), 2);
    }

    #[test]
    fn response_schema_ignores_values_and_array_counts_but_detects_new_fields() {
        let first =
            serde_json::json!({"count":1,"items":[{"id":"one","name":"A","team":{"id":"t1"}}]});
        let same = serde_json::json!({"count":2,"items":[{"id":"two","name":"B","team":{"id":"t2"}},{"id":"three","name":"C","team":{"id":"t3"}}]});
        let changed = serde_json::json!({"count":2,"items":[{"id":"two","name":"B","email":"private","team":{"id":"t2"}}]});
        let first_hash = response_schema_fingerprint(&first).unwrap();
        assert_eq!(first_hash, response_schema_fingerprint(&same).unwrap());
        assert_ne!(first_hash, response_schema_fingerprint(&changed).unwrap());
    }

    #[test]
    fn empty_arrays_do_not_define_a_response_schema() {
        let empty = serde_json::json!({"data": [], "count": 0});
        let populated = serde_json::json!({"data": [{"id": "1", "name": "A"}], "count": 1});

        assert!(contains_empty_array_schema(&empty));
        assert!(!contains_empty_array_schema(&populated));
        assert_eq!(response_schema_fingerprint(&empty), None);
        assert!(response_schema_fingerprint(&populated).is_some());

        let nested_record_array = serde_json::json!({"data": [{"id": "1", "skills": []}]});
        assert!(!contains_empty_array_schema(&nested_record_array));
        assert!(response_schema_fingerprint(&nested_record_array).is_some());
        let nested_empty_collection = serde_json::json!({"result": {"data": []}});
        assert!(contains_empty_array_schema(&nested_empty_collection));
        let raw_json = serde_json::json!(r#"{"data":[]}"#);
        assert!(contains_empty_array_schema(&raw_json));
        let ordinary_text = serde_json::json!({"description": "[]"});
        assert!(!contains_empty_array_schema(&ordinary_text));
    }

    #[test]
    fn response_schema_ignores_null_and_missing_optional_fields_in_array_records() {
        let first = serde_json::json!({
            "data": [
                {"id": "1", "name": "A", "team": {"id": "t1", "name": "Team"}},
                {"id": "2", "name": "B", "team": {"id": "t2", "name": "Team"}}
            ]
        });
        let same_schema = serde_json::json!({
            "data": [
                {"id": "3", "name": "C", "team": {"id": "t3", "name": "Other"}, "phone": null},
                {"id": "4", "name": null, "team": {"id": "t4", "name": "Other"}},
                {"id": "5", "team": {"id": "t5", "name": "Other"}}
            ]
        });
        let changed_schema = serde_json::json!({
            "data": [
                {"id": "6", "name": "D", "team": {"id": "t6", "name": "Other"}, "new_field": true}
            ]
        });
        let original = response_schema_fingerprint(&first).unwrap();
        assert_eq!(original, response_schema_fingerprint(&same_schema).unwrap());
        assert_ne!(
            original,
            response_schema_fingerprint(&changed_schema).unwrap()
        );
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
