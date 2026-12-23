//! Versioned stdin/stdout protocol for explicitly invoked backend operations.
//!
//! This module deliberately does not perform logging or process execution. Backend binaries
//! own their operation allowlists and must keep diagnostics on stderr or configured log files.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{Read, Write};

pub const PROCESS_PROTOCOL_VERSION: u32 = 1;
pub const MAX_REQUEST_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_REQUEST_ID_BYTES: usize = 128;
pub const MAX_OPERATION_BYTES: usize = 96;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessRequest {
    pub protocol_version: u32,
    pub request_id: String,
    pub operation: String,
    #[serde(default = "empty_payload")]
    pub payload: Value,
}

fn empty_payload() -> Value {
    Value::Object(serde_json::Map::new())
}

impl ProcessRequest {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        if self.protocol_version != PROCESS_PROTOCOL_VERSION {
            return Err(ProtocolError::new(
                "unsupported_protocol_version",
                format!(
                    "Unsupported process protocol version: {}",
                    self.protocol_version
                ),
            ));
        }
        if self.request_id.trim().is_empty()
            || self.request_id.len() > MAX_REQUEST_ID_BYTES
            || self.request_id.chars().any(char::is_control)
        {
            return Err(ProtocolError::new(
                "invalid_request_id",
                "request_id must be non-empty, contain no control characters, and fit within 128 bytes",
            ));
        }
        if self.operation.trim().is_empty()
            || self.operation.len() > MAX_OPERATION_BYTES
            || !self.operation.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'_'
            })
        {
            return Err(ProtocolError::new(
                "invalid_operation",
                "operation must be a non-empty lowercase identifier of at most 96 bytes",
            ));
        }
        if !self.payload.is_object() {
            return Err(ProtocolError::new(
                "invalid_payload",
                "payload must be a JSON object",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProcessError {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracking_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProcessResponse {
    pub protocol_version: u32,
    pub request_id: String,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ProcessError>,
}

impl ProcessResponse {
    pub fn success(request_id: impl Into<String>, data: Value) -> Self {
        Self {
            protocol_version: PROCESS_PROTOCOL_VERSION,
            request_id: request_id.into(),
            ok: true,
            data: Some(data),
            error: None,
        }
    }

    pub fn failure(
        request_id: impl Into<String>,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            protocol_version: PROCESS_PROTOCOL_VERSION,
            request_id: request_id.into(),
            ok: false,
            data: None,
            error: Some(ProcessError {
                code: code.into(),
                message: message.into(),
                http_status: None,
                tracking_id: None,
            }),
        }
    }

    pub fn validate(&self, expected_request_id: &str) -> Result<(), ProtocolError> {
        if self.protocol_version != PROCESS_PROTOCOL_VERSION {
            return Err(ProtocolError::new(
                "unsupported_protocol_version",
                "Child process returned an unsupported protocol version",
            ));
        }
        if self.request_id != expected_request_id {
            return Err(ProtocolError::new(
                "request_id_mismatch",
                "Child process response request_id did not match the request",
            ));
        }
        if (self.ok && (self.error.is_some() || self.data.is_none()))
            || (!self.ok && (self.error.is_none() || self.data.is_some()))
        {
            return Err(ProtocolError::new(
                "invalid_response",
                "Child process response must contain either data on success or an error on failure",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtocolError {
    pub code: &'static str,
    pub message: String,
}

impl ProtocolError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for ProtocolError {}

/// Read exactly one bounded JSON request. serde_json rejects trailing non-whitespace data.
pub fn read_request<R: Read>(reader: R) -> Result<ProcessRequest, ProtocolError> {
    let mut bytes = Vec::new();
    reader
        .take((MAX_REQUEST_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| ProtocolError::new("request_read_failed", "Could not read process request"))?;
    if bytes.len() > MAX_REQUEST_BYTES {
        return Err(ProtocolError::new(
            "request_too_large",
            "Process request exceeded the 2 MiB limit",
        ));
    }
    let request: ProcessRequest = serde_json::from_slice(&bytes).map_err(|_| {
        ProtocolError::new(
            "malformed_json",
            "Process request was not one valid JSON object",
        )
    })?;
    request.validate()?;
    Ok(request)
}

/// Write one compact JSON response and a newline; callers must reserve stdout for this function.
pub fn write_response<W: Write>(
    mut writer: W,
    response: &ProcessResponse,
) -> Result<(), ProtocolError> {
    serde_json::to_writer(&mut writer, response).map_err(|_| {
        ProtocolError::new(
            "response_write_failed",
            "Could not serialize process response",
        )
    })?;
    writer.write_all(b"\n").map_err(|_| {
        ProtocolError::new("response_write_failed", "Could not finish process response")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn request_json() -> Vec<u8> {
        serde_json::to_vec(&ProcessRequest {
            protocol_version: PROCESS_PROTOCOL_VERSION,
            request_id: "req-123".into(),
            operation: "users-list".into(),
            payload: json!({"active": true}),
        })
        .unwrap()
    }

    #[test]
    fn accepts_valid_request_and_payload() {
        let request = read_request(request_json().as_slice()).unwrap();
        assert_eq!(request.request_id, "req-123");
        assert_eq!(request.operation, "users-list");
        assert_eq!(request.payload["active"], true);
    }

    #[test]
    fn rejects_malformed_and_multiple_json_documents() {
        assert_eq!(
            read_request(b"{".as_slice()).unwrap_err().code,
            "malformed_json"
        );
        let mut bytes = request_json();
        bytes.extend_from_slice(br#" {"extra":true}"#);
        assert_eq!(
            read_request(bytes.as_slice()).unwrap_err().code,
            "malformed_json"
        );
    }

    #[test]
    fn rejects_oversized_request() {
        let bytes = vec![b' '; MAX_REQUEST_BYTES + 1];
        assert_eq!(
            read_request(bytes.as_slice()).unwrap_err().code,
            "request_too_large"
        );
    }

    #[test]
    fn rejects_unsupported_version_and_invalid_operation() {
        let mut request: ProcessRequest = serde_json::from_slice(&request_json()).unwrap();
        request.protocol_version = PROCESS_PROTOCOL_VERSION + 1;
        assert_eq!(
            request.validate().unwrap_err().code,
            "unsupported_protocol_version"
        );
        request.protocol_version = PROCESS_PROTOCOL_VERSION;
        request.operation = "Users List".into();
        assert_eq!(request.validate().unwrap_err().code, "invalid_operation");
    }

    #[test]
    fn rejects_invalid_request_ids_and_non_object_payloads() {
        let mut request: ProcessRequest = serde_json::from_slice(&request_json()).unwrap();
        request.request_id = "bad\nrequest".into();
        assert_eq!(request.validate().unwrap_err().code, "invalid_request_id");
        request.request_id = "x".repeat(MAX_REQUEST_ID_BYTES + 1);
        assert_eq!(request.validate().unwrap_err().code, "invalid_request_id");
        request.request_id = "req-123".into();
        request.payload = json!([1, 2, 3]);
        assert_eq!(request.validate().unwrap_err().code, "invalid_payload");
    }

    #[test]
    fn validates_response_shape_and_request_id() {
        let response = ProcessResponse::success("req-123", json!({"users": []}));
        assert!(response.validate("req-123").is_ok());
        assert_eq!(
            response.validate("other").unwrap_err().code,
            "request_id_mismatch"
        );
        let invalid = ProcessResponse {
            protocol_version: PROCESS_PROTOCOL_VERSION,
            request_id: "req-123".into(),
            ok: true,
            data: None,
            error: Some(ProcessError {
                code: "bad".into(),
                message: "bad".into(),
                http_status: None,
                tracking_id: None,
            }),
        };
        assert_eq!(
            invalid.validate("req-123").unwrap_err().code,
            "invalid_response"
        );
    }

    #[test]
    fn process_errors_keep_backward_compatible_optional_http_metadata() {
        let legacy = serde_json::json!({
            "protocol_version": PROCESS_PROTOCOL_VERSION,
            "request_id": "req-123",
            "ok": false,
            "error": {"code": "operation_failed", "message": "Failed"}
        });
        let parsed: ProcessResponse = serde_json::from_value(legacy).unwrap();
        let error = parsed.error.unwrap();
        assert_eq!(error.http_status, None);
        assert_eq!(error.tracking_id, None);

        let mut response = ProcessResponse::failure("req-123", "upstream_http_error", "Forbidden");
        let error = response.error.as_mut().unwrap();
        error.http_status = Some(403);
        error.tracking_id = Some("req-abc-123".to_string());
        let serialized = serde_json::to_value(response).unwrap();
        assert_eq!(serialized["error"]["http_status"], 403);
        assert_eq!(serialized["error"]["tracking_id"], "req-abc-123");
    }

    #[test]
    fn writes_one_json_response_line() {
        let response = ProcessResponse::success("req-123", json!({"count": 1}));
        let mut output = Vec::new();
        write_response(&mut output, &response).unwrap();
        assert_eq!(output.last(), Some(&b'\n'));
        let parsed: ProcessResponse = serde_json::from_slice(&output).unwrap();
        assert_eq!(parsed.request_id, "req-123");
    }
}
