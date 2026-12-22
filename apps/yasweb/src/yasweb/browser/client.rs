use anyhow::{Context, Result};
use headless_chrome::{
    protocol::cdp::{types::Event, Network, Runtime},
    Browser, Tab,
};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tracing::{info, trace, warn};

use crate::yasweb::diagnostics::redact_json;

// `Browser::new_tab` waits for a CDP target-created event. Serialize calls so
// concurrent report jobs cannot race while opening tabs.
static NEW_TAB_LOCK: Mutex<()> = Mutex::new(());

/// Opens an isolated browser tab for one report execution, retrying transient CDP failures.
///
/// # Examples
///
/// ```no_run
/// use headless_chrome::Browser;
/// use yasweb_app::yasweb::browser::client::get_or_create_tab;
///
/// # fn example(browser: std::sync::Arc<Browser>) -> anyhow::Result<()> {
/// let tab = get_or_create_tab(&browser)?;
/// # Ok(())
/// # }
/// ```
///
/// [`Browser`]: https://docs.rs/chromiumoxide/latest/chromiumoxide/browser/struct.Browser.html
pub fn get_or_create_tab(browser: &Arc<Browser>) -> Result<Arc<Tab>> {
    let _guard = NEW_TAB_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut last_error = None;

    // Each report needs its own tab; sharing the first tab lets concurrent reports
    // navigate or manipulate the same page.
    for attempt in 1..=3 {
        match browser.new_tab() {
            Ok(tab) => return Ok(tab),
            Err(err) => {
                warn!(
                    "Failed to open isolated browser tab (attempt {}/3): {:#}",
                    attempt, err
                );
                last_error = Some(err);
                if attempt < 3 {
                    std::thread::sleep(Duration::from_millis(250 * attempt));
                }
            }
        }
    }

    match last_error {
        Some(err) => Err(err).context("Failed to open a new isolated browser tab after 3 attempts"),
        None => Err(anyhow::anyhow!("Tab creation did not run")),
    }
}

pub fn enable_network_logging(
    tab: &Arc<Tab>,
) -> Result<Weak<dyn headless_chrome::browser::tab::EventListener<Event> + Send + Sync>> {
    // Log.enable captures browser console entries. Network.enable is separate and is
    // required for request/response events. Large buffers preserve XHR bodies for diagnostics.
    tab.enable_log()
        .context("Failed to enable browser log domain")?;
    let network_enable = serde_json::from_value::<Network::Enable>(serde_json::json!({
        "maxTotalBufferSize": 32_000_000,
        "maxResourceBufferSize": 16_000_000,
        "maxPostDataSize": 16_000_000
    }))
    .context("Could not build CDP Network.enable parameters")?;
    tab.call_method(network_enable)
        .context("Failed to enable browser network domain")?;
    tab.call_method(Runtime::Enable(None))
        .context("Failed to enable browser runtime exception events")?;

    let events = tab
        .add_event_listener(Arc::new(move |event: &Event| match event {
            Event::NetworkRequestWillBeSent(req) => {
                let request = serde_json::to_value(&req.params.request)
                    .map(|value| redact_json(&value))
                    .unwrap_or_else(|_| serde_json::json!({"serialization": "failed"}));
                trace!(
                    target: "yasweb::browser_network",
                    event = "request_will_be_sent",
                    request_id = ?req.params.request_id,
                    request = %request,
                    "YASWEB BROWSER NETWORK REQUEST"
                );
            }
            Event::NetworkResponseReceived(res) => {
                let response = serde_json::to_value(&res.params.response)
                    .map(|value| redact_json(&value))
                    .unwrap_or_else(|_| serde_json::json!({"serialization": "failed"}));
                trace!(
                    target: "yasweb::browser_network",
                    event = "response_received",
                    request_id = ?res.params.request_id,
                    response = %response,
                    "YASWEB BROWSER NETWORK RESPONSE"
                );
            }
            Event::NetworkRequestWillBeSentExtraInfo(extra) => {
                let headers = serde_json::to_value(&extra.params)
                    .map(|value| redact_json(&value))
                    .unwrap_or_else(|_| serde_json::json!({"serialization": "failed"}));
                trace!(
                    target: "yasweb::browser_network",
                    event = "request_headers_extra_info",
                    details = %headers,
                    "YASWEB BROWSER REQUEST EXTRA HEADERS"
                );
            }
            Event::NetworkResponseReceivedExtraInfo(extra) => {
                let headers = serde_json::to_value(&extra.params)
                    .map(|value| redact_json(&value))
                    .unwrap_or_else(|_| serde_json::json!({"serialization": "failed"}));
                trace!(
                    target: "yasweb::browser_network",
                    event = "response_headers_extra_info",
                    details = %headers,
                    "YASWEB BROWSER RESPONSE EXTRA HEADERS"
                );
            }
            Event::LogEntryAdded(entry) => {
                let details = serde_json::to_value(&entry.params)
                    .map(|value| redact_json(&value))
                    .unwrap_or_else(|_| serde_json::json!({"serialization": "failed"}));
                let severity = details
                    .get("entry")
                    .and_then(|value| value.get("level"))
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("unknown");
                if severity.eq_ignore_ascii_case("error")
                    || severity.eq_ignore_ascii_case("warning")
                {
                    warn!(
                        target: "yasweb::browser_console",
                        event = "console_log_entry",
                        severity,
                        details = %details,
                        "YASWEB BROWSER CONSOLE / VALIDATION MESSAGE"
                    );
                } else {
                    trace!(
                        target: "yasweb::browser_console",
                        event = "console_log_entry",
                        severity,
                        details = %details,
                        "YASWEB BROWSER CONSOLE / VALIDATION MESSAGE"
                    );
                }
            }
            Event::RuntimeExceptionThrown(exception) => {
                let details = serde_json::to_value(&exception.params)
                    .map(|value| redact_json(&value))
                    .unwrap_or_else(|_| serde_json::json!({"serialization": "failed"}));
                warn!(
                    target: "yasweb::browser_console",
                    event = "javascript_exception",
                    details = %details,
                    "YASWEB BROWSER JAVASCRIPT EXCEPTION"
                );
            }
            Event::NetworkLoadingFinished(finished) => {
                trace!(
                    target: "yasweb::browser_network",
                    event = "loading_finished",
                    request_id = ?finished.params.request_id,
                    encoded_data_length = finished.params.encoded_data_length,
                    "YASWEB BROWSER NETWORK RESPONSE COMPLETED"
                );
            }
            Event::NetworkLoadingFailed(failed) => {
                let failure = serde_json::to_value(&failed.params)
                    .map(|value| redact_json(&value))
                    .unwrap_or_else(|_| serde_json::json!({"serialization": "failed"}));
                warn!(
                    target: "yasweb::browser_network",
                    event = "loading_failed",
                    failure = %failure,
                    "YASWEB BROWSER NETWORK REQUEST FAILED"
                );
            }
            Event::NetworkWebSocketCreated(event) => {
                let details = serde_json::to_value(&event.params)
                    .map(|value| redact_json(&value))
                    .unwrap_or_else(|_| serde_json::json!({"serialization": "failed"}));
                trace!(
                    target: "yasweb::browser_network",
                    event = "websocket_created",
                    details = %details,
                    "YASWEB BROWSER WEBSOCKET CREATED"
                );
            }
            Event::NetworkWebSocketWillSendHandshakeRequest(event) => {
                let details = serde_json::to_value(&event.params)
                    .map(|value| redact_json(&value))
                    .unwrap_or_else(|_| serde_json::json!({"serialization": "failed"}));
                trace!(
                    target: "yasweb::browser_network",
                    event = "websocket_handshake_request",
                    details = %details,
                    "YASWEB BROWSER WEBSOCKET HANDSHAKE REQUEST"
                );
            }
            Event::NetworkWebSocketHandshakeResponseReceived(event) => {
                let details = serde_json::to_value(&event.params)
                    .map(|value| redact_json(&value))
                    .unwrap_or_else(|_| serde_json::json!({"serialization": "failed"}));
                trace!(
                    target: "yasweb::browser_network",
                    event = "websocket_handshake_response",
                    details = %details,
                    "YASWEB BROWSER WEBSOCKET HANDSHAKE RESPONSE"
                );
            }
            Event::NetworkWebSocketFrameSent(event) => {
                let details = serde_json::to_value(&event.params)
                    .map(|value| redact_json(&value))
                    .unwrap_or_else(|_| serde_json::json!({"serialization": "failed"}));
                trace!(
                    target: "yasweb::browser_network",
                    event = "websocket_frame_sent",
                    details = %details,
                    "YASWEB BROWSER WEBSOCKET FRAME SENT"
                );
            }
            Event::NetworkWebSocketFrameReceived(event) => {
                let details = serde_json::to_value(&event.params)
                    .map(|value| redact_json(&value))
                    .unwrap_or_else(|_| serde_json::json!({"serialization": "failed"}));
                trace!(
                    target: "yasweb::browser_network",
                    event = "websocket_frame_received",
                    details = %details,
                    "YASWEB BROWSER WEBSOCKET FRAME RECEIVED"
                );
            }
            Event::NetworkWebSocketFrameError(event) => {
                let details = serde_json::to_value(&event.params)
                    .map(|value| redact_json(&value))
                    .unwrap_or_else(|_| serde_json::json!({"serialization": "failed"}));
                warn!(
                    target: "yasweb::browser_network",
                    event = "websocket_frame_error",
                    details = %details,
                    "YASWEB BROWSER WEBSOCKET FRAME ERROR"
                );
            }
            Event::NetworkWebSocketClosed(event) => {
                let details = serde_json::to_value(&event.params)
                    .map(|value| redact_json(&value))
                    .unwrap_or_else(|_| serde_json::json!({"serialization": "failed"}));
                trace!(
                    target: "yasweb::browser_network",
                    event = "websocket_closed",
                    details = %details,
                    "YASWEB BROWSER WEBSOCKET CLOSED"
                );
            }
            Event::NetworkEventSourceMessageReceived(event) => {
                let details = serde_json::to_value(&event.params)
                    .map(|value| redact_json(&value))
                    .unwrap_or_else(|_| serde_json::json!({"serialization": "failed"}));
                trace!(
                    target: "yasweb::browser_network",
                    event = "event_source_message_received",
                    details = %details,
                    "YASWEB BROWSER EVENTSOURCE MESSAGE"
                );
            }
            _ => {}
        }))
        .context("Failed to add event listener")?;

    info!("YASWEB detailed browser network diagnostics enabled");
    Ok(events)
}

#[cfg(test)]
mod network_logging_tests {
    use crate::yasweb::diagnostics::redact_json;
    use serde_json::json;

    #[test]
    fn browser_network_payload_redaction_keeps_headers_and_body_shape() {
        let event = json!({
            "method": "POST",
            "headers": {
                "x-tenant-id": "TENANT",
                "authorization": "Bearer secret"
            },
            "postData": "{\"accessToken\":\"secret\",\"reportId\":42}"
        });
        let safe = redact_json(&event);
        assert_eq!(safe["headers"]["x-tenant-id"], "TENANT");
        assert_eq!(safe["headers"]["authorization"], "[REDACTED]");
        let post_data: serde_json::Value =
            serde_json::from_str(safe["postData"].as_str().unwrap()).unwrap();
        assert_eq!(post_data["accessToken"], "[REDACTED]");
        assert_eq!(post_data["reportId"], 42);
        assert!(!safe.to_string().contains("Bearer secret"));
        assert!(!safe.to_string().contains("secret"));
    }
}
