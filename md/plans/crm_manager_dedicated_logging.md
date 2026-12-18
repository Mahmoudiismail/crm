# CRM Manager Dedicated Logging

## Goal
Give CRM Manager an independently diagnosable log without creating a separate process or changing Runner's existing logging behavior.

## Scope
- Add a dedicated `logs/crm_manager.log` file managed by Runner.
- Record CRM Manager page/API requests with UTC timestamp, request method/path, duration, HTTP status, outcome, and the existing build/session/process metadata.
- Record structured data-collection milestones and safe result counts for CRM and Webex/WXCC inventories.
- Record the complete failure chain for Webex catalog operations (including Places): Runner dispatch, child process exit/timeout, and sanitized error response.
- Never write access tokens, authorization headers, passwords, full request bodies, or sensitive user data.
- Keep `runner.log` as the general Runner log and preserve existing API response contracts.

## Implementation
1. Add a small asynchronous CRM Manager log writer in Runner, using the executable-adjacent logs directory and append-only writes.
2. Add a stable metadata header when the file is first created or recreated, including app name, full build commit, build profile/target, session ID, PID, and UTC start time.
3. Instrument CRM Manager page and API routes at the HTTP dispatch boundary so successes, client errors, and internal failures are visible with request duration and status.
4. Add focused operation-level diagnostics around the Webex catalog subprocess bridge so Places and other inventory reads log operation name, executable, elapsed time, exit status, and sanitized failure reason.
5. Add regression tests for route classification, redaction, and log record formatting/writer behavior where supported by existing test structure.
6. Update Runner and architecture documentation.

## Verification
- Run formatting, Clippy, Rust tests, and release build through GitHub Actions after implementation.
- Manually review the complete diff against this plan and ensure no credentials or user PII are logged.
- Do not merge the PR.
