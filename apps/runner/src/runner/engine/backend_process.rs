//! Bounded request/response transport for first-party backend processes.
//!
//! This is intentionally separate from task execution: task stdout/stderr are logs, while this
//! transport reserves stdout for one versioned JSON response and never exposes child diagnostics.

use anyhow::{Context, Result};
use crm_tool::process_contract::{ProcessRequest, ProcessResponse, MAX_REQUEST_BYTES};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

const MAX_RESPONSE_BYTES: usize = 64 * 1024 * 1024;
const MAX_DIAGNOSTIC_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendProcessError {
    pub code: &'static str,
    pub message: String,
    /// True when a mutating operation may have completed even though no valid response arrived.
    pub outcome_unknown: bool,
}

impl std::fmt::Display for BackendProcessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for BackendProcessError {}

impl BackendProcessError {
    fn new(code: &'static str, message: impl Into<String>, outcome_unknown: bool) -> Self {
        Self {
            code,
            message: message.into(),
            outcome_unknown,
        }
    }
}

/// Invoke an owning backend executable using the shared stdin/stdout JSON protocol.
pub async fn run_backend_process(
    executable: &Path,
    request: &ProcessRequest,
    timeout: Duration,
    config_path: Option<&Path>,
) -> std::result::Result<ProcessResponse, BackendProcessError> {
    let (_sender, receiver) = tokio::sync::watch::channel(false);
    run_backend_process_cancellable(executable, request, timeout, config_path, receiver).await
}

pub async fn run_backend_process_cancellable(
    executable: &Path,
    request: &ProcessRequest,
    timeout: Duration,
    config_path: Option<&Path>,
    mut cancellation: tokio::sync::watch::Receiver<bool>,
) -> std::result::Result<ProcessResponse, BackendProcessError> {
    request
        .validate()
        .map_err(|error| BackendProcessError::new(error.code, error.message, false))?;

    let request_bytes = serde_json::to_vec(request).map_err(|_| {
        BackendProcessError::new(
            "request_serialization_failed",
            "Could not serialize backend request",
            false,
        )
    })?;
    if request_bytes.len() > MAX_REQUEST_BYTES {
        return Err(BackendProcessError::new(
            "request_too_large",
            "Backend request exceeded the 2 MiB limit",
            false,
        ));
    }

    let mut command = tokio::process::Command::new(executable);
    command.arg("--process-request");
    if let Some(config_path) = config_path {
        command.arg("--config").arg(config_path);
    }
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    // Backend helpers are protocol-driven background workers, not interactive consoles.
    // Keep them attached to Runner through stdio while preventing extra Windows console windows.
    crate::runner::engine::process::configure_hidden_console(command.as_std_mut());

    let mut child = command.spawn().map_err(|_| {
        BackendProcessError::new(
            "process_spawn_failed",
            "Could not start backend process",
            false,
        )
    })?;

    let stdin = child.stdin.take().ok_or_else(|| {
        BackendProcessError::new(
            "process_stdin_unavailable",
            "Backend stdin was unavailable",
            false,
        )
    })?;
    let stdout = child.stdout.take().ok_or_else(|| {
        BackendProcessError::new(
            "process_stdout_unavailable",
            "Backend stdout was unavailable",
            false,
        )
    })?;
    let stderr = child.stderr.take().ok_or_else(|| {
        BackendProcessError::new(
            "process_stderr_unavailable",
            "Backend stderr was unavailable",
            false,
        )
    })?;

    let exchange = async {
        let write_request = async move {
            let mut stdin = stdin;
            stdin.write_all(&request_bytes).await?;
            stdin.shutdown().await
        };
        let read_stdout = read_capped(stdout, MAX_RESPONSE_BYTES);
        let read_stderr = read_capped(stderr, MAX_DIAGNOSTIC_BYTES);
        let (status, write_result, stdout_result, _stderr_result) =
            tokio::join!(child.wait(), write_request, read_stdout, read_stderr);
        let status = status.context("Failed waiting for backend process")?;
        write_result.context("Failed writing backend request")?;
        let (response_bytes, response_overflow) = stdout_result?;
        if response_overflow {
            anyhow::bail!("Backend response exceeded the 64 MiB limit");
        }
        if !status.success() {
            anyhow::bail!("Backend process exited unsuccessfully");
        }
        Ok::<Vec<u8>, anyhow::Error>(response_bytes)
    };

    let response_bytes = tokio::select! {
        _ = cancellation.changed() => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err(BackendProcessError::new("backend_cancelled", "Backend operation was cancelled because its query was superseded", false));
        }
        result = tokio::time::timeout(timeout, exchange) => match result {
            Ok(Ok(bytes)) => bytes,
            Ok(Err(_)) => return Err(BackendProcessError::new("backend_exchange_failed", "Backend process did not complete a valid request/response exchange", true)),
            Err(_) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                return Err(BackendProcessError::new("backend_timeout", "Backend process timed out; the operation outcome may be unknown", true));
            }
        }
    };

    let response: ProcessResponse = serde_json::from_slice(&response_bytes).map_err(|_| {
        BackendProcessError::new(
            "invalid_backend_response",
            "Backend process returned invalid JSON",
            true,
        )
    })?;
    response
        .validate(&request.request_id)
        .map_err(|error| BackendProcessError::new(error.code, error.message, true))?;
    Ok(response)
}

async fn read_capped<R: AsyncRead + Unpin>(mut reader: R, limit: usize) -> Result<(Vec<u8>, bool)> {
    let mut captured = Vec::with_capacity(limit.min(8192));
    let mut buffer = [0u8; 8192];
    let mut overflow = false;
    loop {
        let count = reader.read(&mut buffer).await?;
        if count == 0 {
            break;
        }
        let remaining = limit.saturating_sub(captured.len());
        let keep = remaining.min(count);
        captured.extend_from_slice(&buffer[..keep]);
        overflow |= keep < count;
    }
    Ok((captured, overflow))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crm_tool::process_contract::PROCESS_PROTOCOL_VERSION;
    use serde_json::json;

    fn request() -> ProcessRequest {
        ProcessRequest {
            protocol_version: PROCESS_PROTOCOL_VERSION,
            request_id: "runner-test-1".to_string(),
            operation: "crm-users-list".to_string(),
            payload: json!({}),
        }
    }

    #[test]
    fn request_is_validated_before_process_spawn() {
        let mut invalid = request();
        invalid.operation = "not allowed".to_string();
        assert_eq!(invalid.validate().unwrap_err().code, "invalid_operation");
    }

    #[test]
    fn response_must_correlate_to_the_request() {
        let response = ProcessResponse::success("another-request", json!({"users": []}));
        assert_eq!(
            response.validate("runner-test-1").unwrap_err().code,
            "request_id_mismatch"
        );
    }

    #[tokio::test]
    async fn response_capture_is_bounded_and_reports_overflow() {
        let input = vec![b'x'; 1024];
        let (captured, overflow) = read_capped(input.as_slice(), 100).await.unwrap();
        assert_eq!(captured.len(), 100);
        assert!(overflow);
    }
}
