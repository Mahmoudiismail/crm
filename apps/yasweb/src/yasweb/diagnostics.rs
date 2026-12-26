//! Shared redaction and formatting helpers for maximum-detail Yasweb diagnostics.
//!
//! Diagnostic logs intentionally retain request/response payload structure, but credential-like
//! fields are redacted before serialization. Report payloads can still contain sensitive business
//! or patient information; keep diagnostic bundles local and share them only after review.

use std::path::PathBuf;

use crm_tool::script_manager::ScriptManager;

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
        "session",
        "sid",
        "privatekey",
        "headerstext",
        "mrn",
        "mrno",
        "medicalrecordno",
        "medicalrecordnumber",
        "medicalrecordid",
        "dob",
        "dateofbirth",
        "birthdate",
        "birthyear",
        "yearofbirth",
        "patientdob",
        "patientbirthdate",
        "patientid",
        "uhid",
        "patientname",
        "firstname",
        "lastname",
        "fullname",
        "displayname",
        "email",
        "phone",
        "mobile",
        "address",
        "contactnumber",
    ]
    .iter()
    .any(|needle| normalized.contains(needle))
}

/// Conservatively hides free-form text that appears to contain credential material.
fn redact_text(text: &str) -> String {
    let normalized = text.to_ascii_lowercase();
    let credential_markers = [
        "bearer ",
        "password",
        "passwd",
        "accesstoken",
        "access_token",
        "refreshtoken",
        "refresh_token",
        "set-cookie",
        "cookie:",
        "cookie=",
        "authorization:",
        "sessionid",
        "session_id",
        "session=",
        "jsessionid",
        "apikey",
        "api_key",
        "secret",
        "mrno",
        "mrn",
        "medicalrecordnumber",
        "medical_record_number",
        "dateofbirth",
        "date_of_birth",
        "dob",
        "patientname",
        "firstname",
        "lastname",
        "email",
        "phone",
        "mobile",
        "address",
        "uhid",
    ];
    if credential_markers
        .iter()
        .any(|marker| normalized.contains(marker))
    {
        "[TEXT REDACTED: CREDENTIAL-LIKE CONTENT]".to_string()
    } else {
        text.to_string()
    }
}

fn is_patient_context_key(key: &str) -> bool {
    let normalized = key
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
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

/// Recursively redacts credentials and patient-identifying fields while preserving safe structure.
pub fn redact_json(value: &Value) -> Value {
    redact_json_in_context(value, false)
}

fn redact_json_in_context(value: &Value, inherited_patient_context: bool) -> Value {
    match value {
        Value::Object(object) => {
            let patient_context =
                inherited_patient_context || object.keys().any(|key| is_patient_context_key(key));
            let mut redacted = Map::new();
            for (key, value) in object {
                let normalized_key = key
                    .chars()
                    .filter(|character| character.is_ascii_alphanumeric())
                    .flat_map(char::to_lowercase)
                    .collect::<String>();
                let generic_patient_field =
                    patient_context && (normalized_key == "name" || normalized_key == "id");
                let safe_value = if is_sensitive_key(key) || generic_patient_field {
                    Value::String(REDACTED.to_string())
                } else if normalized_key == "url" || normalized_key == "documenturl" {
                    value
                        .as_str()
                        .and_then(|url| reqwest::Url::parse(url).ok())
                        .map(|url| Value::String(redact_url(&url)))
                        .unwrap_or_else(|| redact_json_in_context(value, patient_context))
                } else if normalized_key == "postdata"
                    || normalized_key == "payloaddata"
                    || (normalized_key == "data" && value.is_string())
                {
                    match value
                        .as_str()
                        .and_then(|body| serde_json::from_str::<Value>(body).ok())
                    {
                        Some(body) => Value::String(
                            serde_json::to_string(&redact_json_in_context(&body, patient_context))
                                .unwrap_or_else(|_| {
                                    "[JSON BODY COULD NOT BE FORMATTED]".to_string()
                                }),
                        ),
                        None if value.is_string() => Value::String(format!(
                            "[NON-JSON PAYLOAD OMITTED; {} chars]",
                            value.as_str().map_or(0, str::len)
                        )),
                        _ => redact_json_in_context(value, patient_context),
                    }
                } else {
                    redact_json_in_context(value, patient_context)
                };
                redacted.insert(key.clone(), safe_value);
            }
            Value::Object(redacted)
        }
        Value::Array(values) => Value::Array(
            values
                .iter()
                .map(|value| redact_json_in_context(value, inherited_patient_context))
                .collect(),
        ),
        Value::String(text) => Value::String(redact_text(text)),
        _ => value.clone(),
    }
}

/// Converts headers to a JSON object, preserving names while redacting credential values.
pub fn redact_headers(headers: &HeaderMap) -> Value {
    let mut values = Map::new();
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
        Ok(text) => redact_text(text),
        Err(_) => format!("[BINARY BODY OMITTED; {} bytes]", body.len()),
    }
}

/// Redacts credential-like query parameter values without removing useful parameter names.
pub fn redact_url(url: &reqwest::Url) -> String {
    let mut safe = url.clone();
    if url.query().is_some() {
        safe.set_query(None);
        safe.query_pairs_mut()
            .extend_pairs(url.query_pairs().map(|(key, value)| {
                let value = if is_sensitive_key(&key) {
                    REDACTED.to_string()
                } else {
                    value.into_owned()
                };
                (key.into_owned(), value)
            }));
    }
    if url.fragment().is_some_and(is_sensitive_key) {
        safe.set_fragment(Some(REDACTED));
    }
    safe.to_string()
}

#[cfg(test)]
mod tests {
    use super::{format_body, redact_headers, redact_json, redact_url, REDACTED};
    use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, COOKIE};
    use serde_json::{json, Value};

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
            "postData": r#"{"userId":"employee-1","password":"plain-secret"}"#,
            "headersText": "Authorization: Bearer plain-secret"
        });
        let actual = redact_json(&event);
        assert!(!actual.to_string().contains("plain-secret"));
        assert!(actual["postData"].as_str().unwrap().contains("employee-1"));
        assert_eq!(actual["headersText"], "[REDACTED]");
    }

    #[test]
    fn redacts_generic_name_and_id_only_within_patient_context() {
        let input = json!({
            "patient": {
                "MRNO": "MR-123",
                "name": "Private Patient",
                "id": "patient-123",
                "related": [{"name": "Private Related Name", "id": "related-123"}]
            },
            "team": {"name": "Support Team", "id": "team-123"}
        });
        let actual = redact_json(&input);
        assert_eq!(actual["patient"]["name"], REDACTED);
        assert_eq!(actual["patient"]["id"], REDACTED);
        assert_eq!(actual["patient"]["related"][0]["name"], REDACTED);
        assert_eq!(actual["patient"]["related"][0]["id"], REDACTED);
        assert_eq!(actual["team"]["name"], "Support Team");
        assert_eq!(actual["team"]["id"], "team-123");
    }

    #[test]
    fn redacts_patient_identifiers_and_birth_details_recursively() {
        let input = json!({
            "MRNO": "MR-123",
            "medical_record_number": "MR-456",
            "patient": {
                "patientName": "Private Patient",
                "phone": "+966500000000",
                "email": "patient@example.invalid",
                "DOB": "1985-04-03",
                "birth_year": 1985,
                "items": [{"MRN": "MR-789", "status": "open"}]
            },
            "safeCount": 2
        });
        let actual = redact_json(&input);
        assert_eq!(actual["MRNO"], "[REDACTED]");
        assert_eq!(actual["medical_record_number"], "[REDACTED]");
        assert_eq!(actual["patient"]["patientName"], "[REDACTED]");
        assert_eq!(actual["patient"]["phone"], "[REDACTED]");
        assert_eq!(actual["patient"]["email"], "[REDACTED]");
        assert_eq!(actual["patient"]["DOB"], "[REDACTED]");
        assert_eq!(actual["patient"]["birth_year"], "[REDACTED]");
        assert_eq!(actual["patient"]["items"][0]["MRN"], "[REDACTED]");
        assert_eq!(actual["patient"]["items"][0]["status"], "open");
        assert_eq!(actual["safeCount"], 2);
        assert!(format_body(b"MRNO: MR-123 DOB: 1985-04-03", false).contains("TEXT REDACTED"));
    }

    #[test]
    fn redacts_non_json_websocket_payloads_but_keeps_safe_json_structure() {
        let event = json!({
            "payloadData": r#"{"reportId":42,"accessToken":"private"}"#
        });
        let safe = redact_json(&event);
        let payload: Value = serde_json::from_str(safe["payloadData"].as_str().unwrap()).unwrap();
        assert_eq!(payload["reportId"], 42);
        assert_eq!(payload["accessToken"], "[REDACTED]");

        let binary_like = json!({"payloadData": "opaque-private-frame"});
        assert!(!redact_json(&binary_like)
            .to_string()
            .contains("opaque-private-frame"));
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
    fn redacts_credentials_embedded_in_plain_text_console_messages() {
        let input = json!({
            "text": "request failed with Authorization: Bearer live-secret"
        });
        let actual = redact_json(&input);
        assert!(!actual.to_string().contains("live-secret"));
        assert!(actual["text"].as_str().unwrap().contains("TEXT REDACTED"));
        assert!(format_body(b"Bearer live-secret", false).contains("TEXT REDACTED"));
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
        let url =
            reqwest::Url::parse("https://example.test/report?tenant=public&access_token=private")
                .unwrap();
        let actual = redact_url(&url);
        assert!(actual.contains("tenant=public"));
        assert!(!actual.contains("private"));
        assert!(actual.contains("%5BREDACTED%5D"));

        let session_url =
            reqwest::Url::parse("https://example.test/report#session=private-session").unwrap();
        assert!(!redact_url(&session_url).contains("private-session"));

        let event = json!({
            "url": "https://example.test/report?session=private-session"
        });
        assert!(!redact_json(&event).to_string().contains("private-session"));
    }
}

/// Embedded source for the operator-facing PowerShell diagnostics utility.
pub const POWERSHELL_DIAGNOSTICS_SCRIPT: &str = include_str!("scripts/Yasweb-Diagnostics.ps1");

/// Installs or reuses the editable diagnostics utility beside the Yasweb executable.
pub fn install_diagnostics_script() -> anyhow::Result<PathBuf> {
    ScriptManager::new().get_or_create_script(
        "yasweb",
        "Yasweb-Diagnostics.ps1",
        POWERSHELL_DIAGNOSTICS_SCRIPT,
    )
}

#[cfg(test)]
mod script_installation_tests {
    use super::POWERSHELL_DIAGNOSTICS_SCRIPT;
    use crm_tool::script_manager::ScriptManager;
    use std::fs;

    fn install_script_with_manager(manager: &ScriptManager) -> anyhow::Result<std::path::PathBuf> {
        manager.get_or_create_script(
            "yasweb",
            "Yasweb-Diagnostics.ps1",
            POWERSHELL_DIAGNOSTICS_SCRIPT,
        )
    }

    #[test]
    fn installs_diagnostics_script_and_preserves_manual_edits() {
        let directory = tempfile::tempdir().unwrap();
        let manager = ScriptManager::with_root_dir(directory.path());

        let path = install_script_with_manager(&manager).unwrap();
        assert!(path.is_file());
        let original = fs::read_to_string(&path).unwrap();
        assert!(original.contains("ValidateSet(\"Run\", \"Collect\", \"Analyze\")"));

        let edited = format!("{original}\n# local operator customization\n");
        fs::write(&path, &edited).unwrap();

        let reused = install_script_with_manager(&manager).unwrap();
        assert_eq!(reused, path);
        assert_eq!(fs::read_to_string(reused).unwrap(), edited);
    }
}
