# Yasweb Maximum-Level Diagnostic Logging Plan

## User-approved scope

Implement maximum-detail diagnostic logging for Yasweb. Do **not** generate a Rust HAR file or introduce a HAR exporter. The primary artifact is a structured, high-detail TRACE log that can be inspected and compared with a browser HAR when needed.

## Existing behavior reviewed

- The Yasweb API client uses reqwest in `apps/yasweb/src/yasweb/api.rs`.
- Browser network logging is implemented in `apps/yasweb/src/yasweb/browser/client.rs` using Chrome DevTools Protocol events, but currently logs only request method/URL and response status/URL/MIME type.
- Browser HTML diagnostics already exist and are controlled by `save_html_diagnostics`.
- The repository logging infrastructure supports TRACE-level file logging; therefore this task must add missing diagnostic events and payload details, not merely change the global log level.
- PR #502 is already merged into main. Preserve its current API authentication behavior.

## Implementation

1. Add structured TRACE diagnostics for every Yasweb API request:
   - request correlation ID, method, sanitized URL, endpoint, request headers, request body, start/end timestamps and elapsed time;
   - response status, response headers, response body, body size, and JSON parse/validation outcomes;
   - transport errors, timeout details, authentication refresh/retry attempts, and final failures.
2. Expand browser CDP network diagnostics:
   - request and response headers, method, sanitized URL, status, MIME type, timing, resource type, and request/response body when CDP makes it available, WebSocket handshakes/frames, and EventSource messages;
   - log loading failures and relevant browser validation/workflow events.
3. Add explicit workflow TRACE events for login stages, report discovery/selection, filter mapping/validation, column retrieval, report-data retrieval, export, and failures.
4. Apply centralized redaction before writing logs. Never record passwords, access/refresh tokens, authorization values, cookies, or other credential-like fields. Preserve header names and indicate redacted values. Keep detailed business/report payload logging available while documenting that logs may contain sensitive operational or patient data and must remain local.
5. Add a hidden `--diagnostics` CLI flag that forces file and console logging to TRACE and enables browser HTML diagnostics without modifying the user's configuration. Add an operator-facing PowerShell utility under `apps/yasweb/src/yasweb/scripts/`, embed it with `include_str!`, and install it beside the executable under `scripts/yasweb/` through `ScriptManager`. It starts a diagnostic run, collects executable logs and browser HTML diagnostics, creates a ZIP bundle, and summarizes TRACE/ERROR entries. Keep the installed script standalone and editable; preserve manual edits through ScriptManager versioning.
6. Update Yasweb operational documentation and this plan with exact paths, usage, capture limits, and security guidance.

## Verification

- Add unit tests for redaction and structured diagnostic formatting.
- Add tests for browser URL/header/body redaction helpers where feasible without a live Chrome instance.
- Run formatting, Yasweb Clippy, and Yasweb tests through CI. Do not claim a check passed unless its result is observed.
- Review the final diff against this complete scope.

## Explicit non-goals

- No Rust-generated HAR file.
- No change to Yasweb authentication semantics from PR #502.
- No automatic upload of diagnostic bundles to GitHub or any remote service.
- No logging of passwords, bearer tokens, refresh tokens, cookies, or authorization secrets.
