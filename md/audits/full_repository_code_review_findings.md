# Full Repository Code Review — Current Findings Register

## Review status

- **Status:** In progress. This is an evidence-based interim report, not a claim that every source file has been fully reviewed.
- **Baseline:** `main` at `95a12932a2ef65e1cc3b92ec9ee075570fa3f31a`.
- **Inventory:** 360 tracked files; 181 Rust/JavaScript/PowerShell source files; 45 test-related paths; six application packages plus shared `crm_tool`.
- **Method:** Source inspection, repository-wide targeted searches, workflow/detector review, test inspection, and validation of historical audit claims against current code.
- **Open PR overlap:** PR #555 is open. Its proposed changes are not part of the reviewed main baseline. It touches shared diagnostics redaction/locking, pagination, and updater rollback; those changes must be reviewed after its final diff is available and must not be duplicated.
- **No source-code fixes have been made on this branch.** Changes so far are limited to the PR workflow and audit/plan documentation.

### Application areas inspected in this pass (not yet exhaustive)
- **Runner:** local GUI HTTP parser/origin checks, route dispatch, CRM Manager frontend flows, working-hours handlers/templates, process execution/cancellation, scheduler/dispatcher, configuration validation.
- **CRM:** configuration/token-store flow, Cognito SRP/refresh, report fetch/download path, GUI pagination/filter/bulk-operation endpoints, CRM Manager backend operations.
- **Tasker:** CSV reader/normalization/filtering/writer, user export, email template and attachment generation, CRM Open Sohail JSON extraction, OPD/Sat Figures/dashboard/department-split modules.
- **YASWEB:** API client/request flow, configuration, browser login/navigation/download/debug modules, API CSV/XLSX export and top-level report orchestration.
- **WxCC Handler:** OAuth authorization/callback/refresh, API client, pagination/rate-limit handling, inventory collection, CSV generation and process protocol.
- **CRM Updater:** update pipeline, ZIP selection/extraction, detached PowerShell orchestration, replacement/rollback/restart script, log archive collection.
- **Shared code and CI:** process protocol, script manager, HTTP diagnostics, affected-package detector/tests, PR workflow and path filters.

This is a targeted module review, not a claim that every function and every test in those applications has been read or executed. Remaining work includes the rest of each module/test suite, runtime regression tests for the confirmed findings, a final comparison against PR #555, and a real Actions run.

## User-directed classification

The user explicitly rejected treating the following as risks merely because the implementation exists: credential/token persistence in the current configuration model, YASWEB HTML diagnostic snapshots, updater staging/authenticity design, and the formatter job's write permission. They are **not findings in this review** and are omitted from the confirmed findings below. They may only be reconsidered if a concrete functional failure or violation of an agreed requirement is demonstrated.

The report distinguishes confirmed defects from optional reliability improvements and unverified observations. Severity is assigned only to confirmed defects.

## Confirmed functional findings

### R-015 — Unreadable configured Tasker email template can result in a blank email
- **Severity:** P2.
- **Evidence:** `apps/tasker/src/tasker/email/client.rs:461-470` reads an existing configured template with `read_to_string`, logs a read error, and substitutes an empty string. It also accepts a successfully read but empty template without validation. The normal flow continues to `send_email_fn` (approximately lines 560-650). `apps/tasker/src/tasker/email/outlook_mail.ps1` assigns the resulting HTML body without rejecting an empty body.
- **Trigger:** A configured non-Call-Center template exists but cannot be read due to access/I/O failure, or it is present but empty.
- **Impact:** Tasker can continue with a blank email instead of failing or deliberately using the built-in template.
- **Correction:** Propagate the read error with path context, or explicitly fall back to the built-in template. Do not silently turn a read failure into an empty body.
- **Regression test:** Inject a template reader that returns an I/O error; assert the send callback is not invoked unless the documented fallback is used.

### R-016 — Malformed Facebook Forms PATCH bodies can cause unintended CRM mutations
- **Severity:** P2.
- **Evidence:** `apps/runner/src/runner/gui/routes.rs` parses PATCH bodies using `serde_json::from_str(...).unwrap_or_default()`. For `/api/crm/facebook/forms/{id}/toggle-enabled`, malformed/empty JSON becomes null and a missing or invalid `is_enabled` value is converted to `false`. The route dispatches `crm-facebook-form-toggle`; `apps/crm/src/main.rs` validates the boolean and calls `toggle_crm_facebook_form`; `apps/crm/src/crm/gui_fetcher.rs:1607-1628` sends that value to the CRM PATCH endpoint.
- **Related path:** For `/api/crm/facebook/forms/{id}/branch`, malformed JSON becomes null and the missing `branch_id` is passed as JSON null. `gui_fetcher.rs:1630-1654` sends that branch update, potentially clearing the assignment.
- **Trigger:** A client sends an empty, malformed, or structurally invalid JSON body, or omits Content-Length on the PATCH request and the parser treats it as a zero-length body.
- **Impact:** A request that should be rejected can instead disable a form or clear its branch assignment.
- **Correction:** Return HTTP 400 for malformed JSON. Require an explicit boolean for `is_enabled`. For branch updates, distinguish an explicitly supplied null (if clearing is supported) from a missing property.
- **Regression tests:** Invalid JSON and missing/wrong-type `is_enabled` must return 400 and never call the backend. Missing `branch_id` must be rejected; explicit null may clear only if that is the documented contract.

### R-017 — Malformed CRM Open Sohail PowerShell output is converted into an empty report and emailed
- **Severity:** P2.
- **Evidence:** `apps/tasker/src/tasker/crm_open_sohail/powershell.rs` logs JSON deserialization failure and returns `Vec::new()` instead of propagating the error. `apps/tasker/src/tasker/crm_open_sohail/mod.rs` then processes the empty vector, generates an HTML report, and proceeds to `reply_all_email`. `reports.rs` produces an empty report body when there are no datasets.
- **Trigger:** PowerShell exits successfully but writes malformed/truncated JSON.
- **Impact:** The task can send a blank CRM Open Sohail report instead of failing.
- **Correction:** Propagate deserialization errors with output-path context and a bounded diagnostic excerpt. Define explicitly whether a valid empty array is acceptable.
- **Regression test:** Assert malformed/truncated JSON returns an error and that the email sender is not called on parse failure.

### R-019 — Working-hours editor inserts stored profile values into HTML without attribute-context escaping
- **Severity:** P2; local Runner GUI, with exploitability dependent on who can supply/import Runner configuration.
- **Evidence:** `apps/runner/src/runner/gui/handlers.rs:645-674` accepts profile IDs and day start/end strings without character/time validation; `apps/runner/src/runner/engine/dispatcher/profile_commands.rs` persists them without additional validation. In `apps/runner/src/runner/gui/templates.rs`, `render_wh_edit_page` inserts `action_url` (built from the stored profile ID) directly into a single-quoted `action` attribute and inserts stored start/end strings directly into single-quoted `value` attributes.
- **Impact:** Crafted profile data can break out of the HTML attribute context when the profile is edited and inject markup/script into the local Runner GUI.
- **Correction:** Validate profile IDs as constrained path-safe identifiers; validate time strings as `HH:MM`; HTML-escape every dynamic attribute value, including the form action and start/end values; URL-encode IDs when building route paths.
- **Regression tests:** Render a profile containing quotes, ampersands, angle brackets, and invalid times; assert no injected attributes/elements are produced. Assert invalid IDs/times are rejected at the handler/dispatcher boundary.

### R-020 — Working-hours update ignores the route ID and trusts the posted hidden ID
- **Severity:** P2.
- **Evidence:** `apps/runner/src/runner/gui/routes.rs:370-374` extracts the target ID from `/working-hours/update/{id}` and passes it to `handle_wh_update`. The handler in `apps/runner/src/runner/gui/handlers.rs` names the parameter `_id` and ignores it; instead, it reads `id` from the request body. `profile_commands.rs` selects the profile to replace using that body-supplied ID.
- **Impact:** A request addressed to profile A can overwrite profile B if the posted ID differs.
- **Correction:** Use the route ID as the authoritative target. Reject a body ID that differs, or remove the ID field from the update body.
- **Regression test:** POST to `/working-hours/update/A` with body `id=B`; assert rejection and verify profile B is unchanged.

## Optional reliability improvements (not merge blockers by themselves)

### R-018 — CRM Manager and WxCC OAuth clients have no explicit request deadline
- **Classification:** Reliability improvement, not a security-risk claim or confirmed functional defect.
- **Evidence:** CRM Manager and CRM report-fetching clients are constructed in `apps/crm/src/main.rs` without setting `timeout` or `connect_timeout`; `apps/crm/src/crm/fetcher.rs` has no per-request timeout for the CRM API calls (the signed-URL downloader has its own request timeout). The Cognito SRP initiate/challenge/refresh flows also construct `reqwest::Client::new()` in `apps/crm/src/crm/auth.rs` (approximately lines 898-1125). WxCC OAuth code exchange and refresh use `reqwest::Client::new()` in `apps/wxcc_handler/src/wxcc/auth.rs`. The main WxCC data client already has a 60-second timeout in `apps/wxcc_handler/src/wxcc/data.rs` and is not included in this observation. Reqwest 0.13.4 documents the default total request timeout as no timeout.
- **Recommendation:** Define service-appropriate connect and total request deadlines for CRM Manager, CRM report API calls, Cognito SRP/challenge/refresh, and WxCC OAuth. Preserve the existing 60-second WxCC data-client timeout. Verify timeout behavior with a local server that never completes a response.
- **Status:** Optional improvement until an agreed timeout policy exists.

## PR Quality Gate

The user clarified that the gate must run only for PRs that change project-affecting files. Documentation-only, workflow-YAML-only, editor/devcontainer metadata-only, and unrelated metadata-only PRs must not trigger it. See `md/plans/pr_quality_gate_project_affecting_scope.md` for the exact path policy.

Implemented on `audit/full-code-review-pr-quality-gate`:
- Added `pull_request.paths` and aligned `push.paths` to project-affecting source, app configuration, dependency, and CI detector files. Documentation-only, workflow-YAML-only, editor/devcontainer metadata-only, and unrelated metadata-only changes are excluded.
- Added a stable aggregate job named **PR Quality Gate**. It always evaluates upstream results, requires detection and formatting to succeed, fails on failure/cancellation, and accepts a conditional job as skipped when the detector says it is not applicable.
- Changed formatting to `cargo fmt --all` and `cargo fmt --all -- --check`, covering every workspace member.
- Changed dependency policy validation from `cargo deny check advisories` to `cargo deny check`, so the configured cargo-deny checks are evaluated.
- The existing validation jobs are still split across separate jobs/runners. The user's preferred final architecture—a single sequential Windows job on one machine (format → PowerShell/JavaScript validation → affected app builds → affected Clippy → affected tests)—has **not** yet been implemented. Keep this as remaining workflow work rather than treating the aggregate job alone as completion.

### Verification status
- **Implemented:** Yes, on the review branch.
- **GitHub Actions run observed:** No. The branch has not yet been exercised by an Actions run.
- **Required status check configured:** No. Repository rules/branch protection could not be read or changed with the available GitHub permissions. A repository administrator must add **PR Quality Gate** as a required check after the workflow is merged to the default branch.
- **Merge protection active:** Not yet confirmed.
- **Path-filter/required-check caveat:** If GitHub branch protection later requires the `PR Quality Gate` check unconditionally, a documentation-only PR that skips this entire workflow may have no check run to satisfy that requirement. Before enabling the required check, decide whether to keep the no-run behavior exactly as requested or allow a tiny always-on skip/summary check for non-project PRs. No required-check setting has been enabled.

### Required test matrix
1. Documentation-only PR: no workflow run.
2. Workflow YAML-only PR: no workflow run.
3. Rust-only PR: affected packages run format, Clippy, tests, and release build.
4. JavaScript-only PR: owning app package must run Rust checks plus JS validation; current detector defect CI-008 is recorded below.
5. PowerShell-only PR: owning app package must run Rust checks plus PowerShell validation; current detector defect CI-008 is recorded below.
6. Dependency-manifest PR: Rust checks plus `cargo audit` and full `cargo deny check`.
7. Shared detector script change: all affected packages and detector tests.
8. Deliberately failing applicable check: **PR Quality Gate** fails.
9. Fork-originated PR: checkout and validations use the fork head.

The gate is deterministic CI validation; it does not replace human semantic code review.

**Known gap:** CI-008 shows that the affected-package detector currently skips `.js` and `.ps1` assets when selecting Rust packages. Script syntax checks still run, but the owning app's Rust tests/build do not. This must be corrected before completion.

## Items awaiting verification

- PR #555's proposed shared HTTP diagnostics redaction and cross-process locking changes; verify actual diff and tests after its final state.
- Whether YASWEB TRACE and shared HTTP diagnostics redact every relevant field in actual CRM/WxCC/YASWEB payload schemas. Do not classify unverified schema assumptions as findings.
- Whether the Webex `GET /v1/licenses` endpoint can paginate for large organizations. `collect_webex_licenses()` currently reads only the first `items` array and does not inspect a `Link` header; verify the endpoint's actual pagination contract/response before classifying this as a truncation defect.
- Confirm the CRM call-log API's representation for an unlinked call's `first_name`/`last_name`. `process_bulk_crm_call()` treats a call as unlinked only when both fields are explicitly JSON null; empty strings or omitted fields bypass contact lookup/creation. Verify actual API samples before classifying this as a defect.
- Confirm whether CRM call-log records always contain a valid `branch_id`. The bulk call workflow falls back to a hard-coded branch UUID when the field is absent; verify that this is an approved business default rather than silently assigning an event to the wrong branch.
- Runner process-tree cancellation behavior and other historical audit claims not yet reproduced.
- Full review of remaining Runner, CRM, Tasker, YASWEB, WxCC Handler, CRM Updater, shared utilities, PowerShell scripts, JavaScript assets, and integration tests.
- Reconcile older audit documents against current code and mark each historical item fixed, stale, accepted, or still open.

## Repository workflow constraints

- Continue on this audit branch.
- PR #555 is currently open. Respect the one-open-PR preference: do not open a second PR until #555 is closed or merged.
- Do not merge automatically.
- Do not claim tests, CI, or branch protection passed until their results are observed.

### R-021 — A failed updater replacement leaves previously stopped applications stopped
- **Classification:** Confirmed update-recovery functional defect.
- **Severity:** P1 when the updater is responsible for automatically restoring service; otherwise P2.
- **Evidence:** `apps/crm_updater/src/crm_updater/scripts/apply_update.ps1:126-197` stops each matching application before the replacement loop. If stopping a later application, staging a source file, verifying a hash, or replacing a file fails, control enters the catch block (approximately lines 314-341). That block restores replaced files when necessary but never restarts the applications that were stopped earlier, including targets configured with autostart enabled. The restart loop exists only on the success path (approximately lines 282-310).
- **Trigger:** Any failure after at least one target application has been stopped but before the script reaches the successful restart phase.
- **Impact:** An update that correctly rolls back binaries can still leave applications configured for autostart offline until a manual restart; applications explicitly configured with autostart disabled are intentionally left stopped.
- **Correction:** Track the exact processes/targets stopped by this update. On failure, restore binaries first, then attempt to restart the original executables using their original working directories and arguments; log restart failures distinctly and return a failed result if service restoration fails.
- **Regression test:** Use temporary executable fixtures and a controlled stop/restart harness. Force a failure on the second replacement after the first app has stopped; assert original file hashes are restored and every previously stopped app is restarted. Also test a failure during the first stage and a failure while stopping a later app.


### R-022 — Tasker skips malformed source CSV files and can still report a successful partial result
- **Classification:** Confirmed data-completeness defect.
- **Severity:** P2.
- **Evidence:** `apps/tasker/src/tasker/csv_task/reader.rs:16-37` treats both an empty header and any error returned by `rdr.headers()` as `Ok(None)`. Both schema discovery and the actual processing loops in `apps/tasker/src/tasker/csv_task/processing.rs:90-111` and the later per-file loop skip `None` and continue. A malformed source file can therefore be silently excluded while Tasker still produces a report from the remaining files.
- **Trigger:** One of the discovered ticket CSV files has an invalid/malformed header (for example, an unterminated quoted field or invalid encoding) alongside otherwise valid input files.
- **Impact:** The generated report can be incomplete without the task failing; downstream email/dashboard output may appear successful despite missing source records.
- **Correction:** Keep the explicit empty-file behavior if intended, but propagate malformed-header errors with the file path. Consider making the distinction explicit: zero-byte/empty CSV may return `None`; parse/encoding errors must return `Err`.
- **Regression test:** Supply one valid CSV and one malformed-header CSV; assert `process_files` fails and does not produce a success report. Keep a separate test proving a genuinely empty file is handled according to the intended policy.


### R-023 — CSV exports do not neutralize spreadsheet formula-leading cell values
- **Classification:** Confirmed CSV export hardening defect; exploitability depends on untrusted text being present in exported fields and the recipient opening the CSV in a spreadsheet application.
- **Severity:** P2.
- **Evidence:** Yasweb API CSV export returns string values unchanged in `apps/yasweb/src/yasweb/api.rs:1801-1809`; CRM Manager ticket/lead/user CSV generation writes supplied field strings unchanged through `csv_data` in `apps/crm/src/crm/gui_fetcher.rs:2763-2778`; its frontend `exportRowsCsv`/`exportCurrent` methods in `apps/runner/src/runner/assets/js/crm-manager.js:461-470` and approximately 2087 onward also quote but do not neutralize formula-leading cells. Tasker writes processed ticket field values directly through `csv::Writer` in `apps/tasker/src/tasker/csv_task/writer.rs:291-327`, the users export in `apps/tasker/src/tasker/users_export.rs` writes department/name/branch/team fields directly, and OPD CSV export writes workbook-derived text values directly in `apps/tasker/src/tasker/opd_task/csv_export.rs`. WxCC inventory CSV generation also writes user/queue fields directly in `apps/wxcc_handler/src/wxcc/data.rs` (`build_csv` and `write_csv_with_bom`). Tasker email CSV attachments write ticket fields directly in `apps/tasker/src/tasker/email/attachments.rs:54-145`. CSV quoting protects delimiters and line breaks, but does not prevent Excel from interpreting a cell beginning with formula characters (for example `=`, `+`, `-`, or `@`) as a formula.
- **Trigger:** A user-controlled or externally sourced CRM/MIS field (such as a name, description, remark, or other text field) begins with a spreadsheet formula marker and the CSV is opened in Excel or another spreadsheet application.
- **Impact:** Spreadsheet formula injection can execute a formula or external-link behavior in the recipient's spreadsheet session. The XLSX path in Yasweb uses explicit string-cell writes and is not covered by this CSV-specific finding.
- **Correction:** Add one shared CSV-safe text-cell encoder that neutralizes formula-leading values (including leading whitespace/control characters before formula markers) while preserving the original business value as much as possible. Apply it to all user-controlled text fields in CSV exports; do not alter numeric cells or identifiers that are intentionally numeric.
- **Regression tests:** Export cells beginning with `=`, `+`, `-`, `@`, tab, carriage return, and leading spaces before formula markers; verify the resulting CSV opens as literal text in Excel-compatible parsers and retains ordinary values unchanged.


### CI-008 — JavaScript and PowerShell app-source changes skip the affected Rust package build/test matrix
- **Classification:** Confirmed CI coverage defect.
- **Severity:** P2.
- **Evidence:** `.github/scripts/detect_affected_packages.py:18-20` skips every `.js` and `.ps1` path before mapping it to its owning app. Its test `.github/scripts/test_detect_affected_packages.py` explicitly asserts that Runner JavaScript, Tasker PowerShell, and shared JavaScript changes select no Rust packages. In `.github/workflows/test.yml:167-233`, Clippy and the Rust test/release-build matrix both run only when the detected package list is non-empty. JavaScript/PowerShell validation jobs run, but they do not rebuild the application that embeds these scripts.
- **Why this affects shipped binaries:** The repository's managed-script rule requires application-owned JavaScript and PowerShell assets to be embedded at build time with `include_str!` and installed through `ScriptManager`. Yasweb also loads managed browser scripts from embedded source. A script change therefore changes the application binary's embedded assets, not just the standalone script syntax.
- **Trigger:** A PR changes only an application-owned `.js` or `.ps1` asset (for example, Runner forms JavaScript or Tasker/Yasweb PowerShell).
- **Impact:** The PR Quality Gate can pass without running Clippy, tests, or a release build for the application binary whose embedded script changed.
- **Correction:** Do not skip `.js`/`.ps1` files in affected-package selection. Map `apps/{package}/...` to that package; treat shared/root script assets as shared changes. Keep the dedicated JavaScript and PowerShell syntax checks as additional validations.
- **Regression tests:** Change the detector tests so Runner JS selects Runner, Tasker PS selects Tasker, Yasweb browser JS selects Yasweb, and shared root JS/PS selects all packages. Add a workflow test confirming the Rust matrix runs for each app-owned script-only PR.


### R-024 — Updater treats process creation as successful application restart
- **Classification:** Confirmed update verification defect.
- **Severity:** P2.
- **Evidence:** `apps/crm_updater/src/crm_updater/scripts/apply_update.ps1:282-309` starts each application with `Start-Process -PassThru`, checks only that a process object with a positive PID was returned, logs “Started ... successfully”, and continues. It does not wait for initialization, confirm the process remains alive, inspect an early exit code, or probe application readiness. The script then logs overall update success.
- **Related recovery gap:** Backups are deleted and `$ReplacementPhaseComplete` is set before the restart loop (approximately lines 270-280), so a restart failure cannot restore the previous binaries through the existing catch path.
- **Trigger:** An updated executable can be created but exits immediately after launch (for example, due to a missing runtime dependency, invalid configuration, or startup exception), or a later application fails to start after earlier apps have already restarted.
- **Impact:** The updater can report a successful update while one or more applications are not actually running; a later restart failure also leaves the new binaries installed without their previous backups.
- **Correction:** Define an application readiness contract. At minimum, wait a bounded startup interval and verify the process is still alive; preferably use an app-specific health/readiness probe. Retain backups until every configured autostart application passes readiness. On failure, restore prior binaries and restart the previous versions, or clearly report a partial update without claiming success.
- **Regression test:** Use a test executable that exits immediately and another that stays alive; assert immediate exit is detected. Simulate failure starting the second app and verify backup retention/rollback and service restoration.


### R-025 — Runner process-tree cleanup performs synchronous process execution from an async future destructor
- **Classification:** Reliability improvement; not a confirmed data-loss or security defect.
- **Evidence:** `apps/runner/src/runner/engine/process.rs:157-195` implements `ProcessTreeGuard::drop`; when the async `run_process` future is cancelled while a child is still active, Drop invokes synchronous `std::process::Command::status()` to run `taskkill /F /T` (or `kill` on Unix). Normal timeout handling uses the asynchronous `terminate_process_tree` path.
- **Operational effect:** Cancellation can block the Tokio worker thread that happens to drop the future while the external process-tree termination command runs.
- **Recommendation:** Keep descendant cleanup reliable, but move cancellation cleanup to a dedicated blocking/supervisor path or ensure process ownership is handled by a supervisor task that can await termination. Do not simply remove tree cleanup.
- **Regression test:** Abort a task running a long-lived child and grandchild while unrelated Tokio tasks continue; assert process-tree termination completes and unrelated tasks are not stalled.
- **Status:** Optional reliability improvement.


### R-026 — Failed YASWEB API exports can leave invocation-specific temporary output behind
- **Classification:** Resource-cleanup improvement; not a confirmed data-integrity or security defect.
- **Evidence:** `apps/yasweb/src/main.rs` creates a dedicated `yasweb_api_downloads_tmp_...` directory in the API branch, writes the CSV/XLSX there with `spawn_blocking`, and only removes that directory through `finalize_download` after a successful export. The `TempDownloadDirGuard` created earlier in the report task owns a different browser-download directory (`yasweb_downloads_tmp_...`), so it does not clean the API directory if report serialization or finalization returns an error.
- **Operational effect:** Repeated failed API exports can leave partial/complete temporary files in the executable directory and consume disk space.
- **Recommendation:** Attach a cleanup guard to the API-specific temporary directory and disarm it only after successful finalization. Keep any output that has already been successfully moved to the final destination.
- **Regression test:** Force CSV/XLSX serialization and finalization failures; assert the API temporary directory is removed while a successful final output remains intact.
- **Status:** Optional cleanup improvement.


### R-027 — CRM Manager creates a Webex identity before validating requested license and WxCC provisioning inputs
- **Classification:** Confirmed multi-step workflow correctness defect.
- **Severity:** P2.
- **Evidence:** `apps/runner/src/runner/assets/js/crm-manager.js`, `createWebexUser()` (approximately lines 1922-1988), calls `/api/webex/users/create` before checking whether `license_ids` is empty and before validating the required WxCC Site, Skill Profile, Desktop/Agent Profile, and Multimedia Profile. The form in `apps/runner/src/runner/gui/templates.rs:1806-1858` does not mark those conditional fields as required and allows submission with no selected license.
- **Trigger:** The user checks “Assign selected Webex licenses” or “Provision as a WxCC Agent” but leaves the license selection empty; or enables WxCC provisioning but leaves one or more required profiles/site unset.
- **Impact:** The operation creates the Webex identity first, then reports an error. In the provisioning case it can also assign licenses before discovering that required WxCC configuration is missing. The UI therefore leaves a partially completed remote workflow after rejecting the user's requested operation.
- **Correction:** Validate every conditionally required field before the first network mutation. If provisioning requires a Contact Center license, validate that a suitable license is selected before creating the identity. Keep post-mutation errors for genuine remote failures and display completed steps distinctly.
- **Regression tests:** Stub the API and submit each invalid combination; assert that no create, license, or provisioning request is sent. Test the valid create-only, create-plus-license, and create-plus-WxCC paths separately.


### R-028 — Global CRM Manager Refresh ignores the selected section outside Tickets and Leads
- **Classification:** Confirmed UI functional defect.
- **Severity:** P2.
- **Evidence:** `apps/runner/src/runner/assets/js/crm-manager.js:1021-1024` selects `mainTab` for refresh only when it is `tickets` or `leads`; otherwise it refreshes `activeTab`. Calls, Assignment Rules, Facebook Forms, and API Log are all selected through `selectManagerTab(...)` but are omitted from the refresh condition. For those sections, the active Users subtab is refreshed instead.
- **Trigger:** The user opens Calls, Assignment Rules, Facebook Forms, or API Log and presses Refresh while `activeTab` still contains `crm` or `webex`.
- **Impact:** The page reloads the active Users subtab instead of the selected section, leaving the visible table/log stale and issuing an unrelated request.
- **Correction:** Use `mainTab === "users" ? activeTab : mainTab` so every non-Users section refreshes itself.
- **Regression test:** Test `calls`, `rules`, `forms`, and `apilog` with `activeTab = "crm"`; invoke `refresh()` and assert the selected section is reloaded, not `crm`.


### R-029 — WxCC bulk-update branch is unreachable from the CRM Manager UI
- **Classification:** Confirmed UI functional defect.
- **Severity:** P2.
- **Evidence:** The only visible Bulk Update button in `apps/runner/src/runner/gui/templates.rs:1511-1517` calls `openBulkEdit()`. That method in `apps/runner/src/runner/assets/js/crm-manager.js` sets `bulkTargetTab = this.activeTab`; the only active-tab values are `crm` and `webex`, and the button is shown only for `activeTab === "webex"`. The template contains WxCC-specific bulk fields behind `x-show="bulkTargetTab==='wxcc'"` at approximately lines 1668-1694, but no control or caller ever sets `bulkTargetTab` to `"wxcc"`.
- **Related ID issue:** The selected-user list stores the Webex directory identity ID (`user.id`/ `user.userId`) in `toggleAllVisible()`; a WxCC bulk update must instead use the matched `wxccUserId` from the merged inventory. Simply exposing the hidden panel would send the wrong identifier for many users.
- **Impact:** Users cannot reach the WxCC bulk-edit form through the UI; the WxCC branch in `runBulkUpdate()` is effectively dead code.
- **Correction:** Add an explicit Webex/WxCC target selector for the bulk operation, filter selected rows to those with a matched WxCC user, map them to `wxccUserId`, and show the corresponding fields. Keep Webex directory IDs for Webex identity updates.
- **Regression tests:** Verify the Webex target uses Webex IDs and identity fields; verify the WxCC target is reachable, excludes users without a WxCC identity, and submits the corresponding WxCC IDs and only WxCC fields.


### R-030 — WxCC Suspend/Activate action sends the current status instead of the inverse
- **Classification:** Confirmed user-action functional defect.
- **Severity:** P2.
- **Evidence:** In `apps/runner/src/runner/gui/templates.rs:1554`, the action label is “Activate User” when `user.active === false` and “Suspend User” otherwise, but the click handler calls `setWxccUserActive(user, user.active !== false)`. For an active user this passes `true` to the Suspend action; for an inactive user it passes `false` to the Activate action. `crm-manager.js:setWxccUserActive()` forwards that boolean unchanged as `{ user_id, active }` to `/api/wxcc/users/update`.
- **Impact:** Clicking either action submits the existing state, so the requested activation/suspension is not performed.
- **Correction:** Pass the inverse state (for example, `user.active === false`) or make the handler accept an explicit action and derive the target state internally.
- **Regression tests:** Active user + Suspend sends `active:false`; inactive user + Activate sends `active:true`. Verify the table refresh reflects the updated state.


### R-031 — CRM Manager bulk operations discard failed selections after partial success
- **Classification:** Confirmed bulk-operation recovery/UX defect.
- **Severity:** P2.
- **Evidence:** `apps/runner/src/runner/assets/js/crm-manager.js:523-543` processes ticket IDs in batches and increments `failed` for a failed chunk, but if any other chunk succeeds it clears the entire `selectedTicketIds` array. Similarly, `crm-manager.js:611-632` clears all `selectedCallIds` when at least one call was linked or one event was created, even when `result.failed > 0`. The call result includes failed call IDs, but the UI displays only the first error.
- **Trigger:** A bulk operation has both successful and failed batches/records.
- **Impact:** Failed records are removed from the current selection and are not directly available for retry; the user must reconstruct the failed set manually. For Calls, the UI hides all but the first per-record error.
- **Correction:** Retain failed IDs in the selection after partial success across Tickets, Calls, and CRM Users; clear only confirmed-success IDs, and display/export a per-record result list (ID, status, error). Preserve the overall summary.
- **Regression tests:** Simulate one successful and one failed ticket batch; assert failed ticket IDs remain selected. Simulate mixed successful/failed call and CRM-user results; assert only successful IDs are removed and every failed ID/error remains visible.


### R-032 — Tasker legacy users export does not normalize split first/last-name values before department lookup
- **Classification:** Confirmed data-mapping correctness defect.
- **Severity:** P2.
- **Evidence:** `apps/tasker/src/tasker/users_export.rs:52-63` trims the full `Name` value but the `Split { first, last }` branch concatenates the raw `First Name` and `Last Name` CSV fields without trimming or whitespace normalization. The resulting string is used as an exact key in `mapping.get(&username)` later in `run()`; mapping keys loaded from the workbook are also not normalized.
- **Trigger:** A legacy users CSV contains leading/trailing whitespace or inconsistent spacing in either name field, while the workbook mapping contains the normalized name.
- **Impact:** The correct department mapping is missed and the output silently falls back to the source Teams value, producing an incorrect department/team export.
- **Correction:** Normalize both workbook mapping keys and CSV names consistently (trim, collapse internal whitespace, and apply a documented case policy) before lookup. Preserve the original display name separately if needed.
- **Regression test:** Verify `" Mahmoud "` + `" Ibrahim  "` matches a workbook key `"Mahmoud Ibrahim"`; test case sensitivity according to the intended mapping policy.


### R-033 — Several persistent CSV outputs overwrite the previous file before the new export is complete
- **Classification:** Confirmed output-durability defect.
- **Severity:** P2.
- **Evidence:** Tasker ticket reports use `File::create(output_file_path)` before writing the BOM, headers, and all records in `apps/tasker/src/tasker/csv_task/writer.rs:291-327`. Tasker users export opens the final destination directly with `WriterBuilder::from_path(&output_path)` in `apps/tasker/src/tasker/users_export.rs`, and OPD export does the same in `apps/tasker/src/tasker/opd_task/csv_export.rs:7-8`, and Sat Figures opens its persistent output directly with `WriterBuilder::from_path(&output_path)` in `apps/tasker/src/tasker/sat_figures.rs`. WxCC writes the BOM plus CSV bytes using `tokio::fs::write(output_path, output)` in `apps/wxcc_handler/src/wxcc/data.rs:1033-1048`; this truncates/replaces an existing file before the write has completed.
- **Trigger:** An output path already contains the last successful report and a later write fails partway through (for example, disk full, I/O interruption, or process termination).
- **Impact:** The last known-good report can be lost or left truncated even though the new export reports failure.
- **Correction:** Write to a unique temporary file in the same directory, flush and sync it, then atomically replace the destination. Preserve the previous file until the new export is complete and validated.
- **Regression test:** Pre-create a known-good output, inject a writer failure after the first chunk, and assert the original file remains byte-for-byte unchanged. Test successful replacement separately.


### R-034 — CRM bulk update reports success when an agent-only action has no Agent Profile to update
- **Classification:** Confirmed bulk-update false-success defect.
- **Severity:** P2.
- **Evidence:** `apps/runner/src/runner/assets/js/crm-manager.js:1551-1561` adds `agent_profile_id` and `agent_profile_update` only when `profile.id` exists. The CRM user filter explicitly allows `no_profile` at `templates.rs:1503`, so such users can be selected. If the selected action is only Agent Status or Sync Email Identity, the generated update item contains only `user_id`. In `apps/crm/src/main.rs:447-502`, the bulk handler performs no mutation when neither `user_update` nor `agent_profile_update` is present, but treats an empty error list as success and increments `updated`.
- **Trigger:** Select a CRM user with no Agent Profile, choose only “Agent active” or “Sync email identity” in Bulk Update CRM, and apply.
- **Impact:** The UI reports that the user was updated although the requested Agent Profile change was not attempted.
- **Correction:** Reject or explicitly mark unsupported per-user actions when no profile exists; optionally create the profile if that is the intended workflow. The backend must reject an update item with no mutation fields instead of counting it as success.
- **Regression tests:** For a user without a profile, an agent-only bulk update must return a per-user failure or perform an explicitly requested profile creation. It must never count a no-op item as updated.


### R-035 — Runner does not apply YASWEB concurrency-limit changes after the first semaphore is created
- **Classification:** Confirmed runtime configuration consistency defect.
- **Severity:** P2.
- **Evidence:** `apps/runner/src/runner/engine/app_lock.rs:23-38` caches one semaphore per app ID and uses `or_insert_with`, so the first requested permit count is permanent for the lifetime of the `AppLockManager`. Later calls with a different limit return the original semaphore. `apps/runner/src/runner/engine/pipeline.rs:17-64` reads Yasweb's configured `concurrency` value from disk on each invocation and passes that current value to `get_semaphore_with_limit`, but the cached semaphore is not resized or replaced.
- **Trigger:** While Runner remains running, change the Yasweb config's `concurrency` from one finite positive value to another (for example, 6 to 2 or 2 to 6) after the first Yasweb run has created the limiter.
- **Impact:** Increasing the configured limit can remain stuck at the old lower cap; reducing the limit can continue to permit more concurrent Yasweb processes than the new configuration allows.
- **Correction:** Reconfigure the per-app semaphore safely when the configured finite limit changes (do not revoke active permits; prevent new permits above the new limit), or explicitly invalidate/recreate the limiter when the Yasweb config changes. Preserve the special meaning of `0` as unlimited.
- **Regression tests:** Create a limiter with six permits, change the config to two and verify new admissions are capped at two after active permits drain. Test the reverse transition and the zero/unlimited transition.


### R-036 — Tasker OPD history merge silently drops existing rows with unrecognized dates or a missing/renamed KSA Time header
- **Classification:** Confirmed historical-data preservation defect.
- **Severity:** P1 when the generated CUS file is the continuing history source; otherwise P2.
- **Evidence:** `apps/tasker/src/tasker/opd_task/csv_history.rs:29-78` accepts any existing header without requiring `KSA Time` and stores rows even when their date cannot be parsed. `apps/tasker/src/tasker/opd_task/merging.rs:46-70` uses column index 0 as a fallback when `KSA Time` is missing, then silently skips every row for which `parse_ksa_date()` returns `None`. The merge continues and `opd_task::run()` exports the reduced dataset when new data exists.
- **Trigger:** The existing CUS history contains a date format outside the three accepted formats (`YYYY-MM-DD`, `MM/DD/YYYY`, `DD/MM/YYYY`), or the required `KSA Time` header is renamed/missing.
- **Impact:** Existing historical rows can disappear from the newly generated CUS output without an error or warning, resulting in an incomplete historical dataset.
- **Correction:** Validate the required `KSA Time` column before processing. Parse and validate every existing history row; if a non-empty date is unrecognized, fail with row number and value rather than silently dropping the row. If legacy formats are expected, add them explicitly with tests.
- **Regression tests:** Use a history file with one valid row and one unsupported date; assert the merge fails and does not replace the output. Test a missing `KSA Time` header separately.


### R-037 — OPD history treats single-digit hour headers as both an hour and an “other” column
- **Classification:** Confirmed CSV schema-generation defect for supported legacy hour formatting.
- **Severity:** P2.
- **Evidence:** `apps/tasker/src/tasker/opd_task/csv_history.rs:23-27` explicitly accepts both zero-padded and non-zero-padded hour headers (for example `08:00` and `8:00`), then normalizes them to `%H:00` when building `hour_columns`. In `apps/tasker/src/tasker/opd_task/merging.rs:29-33`, `other_cols` excludes a header only when its raw text exactly matches a normalized hour string. Therefore a supported header `8:00` is not equal to `08:00` and is incorrectly added to `other_cols`. `csv_export.rs` writes both `all_hours` and `other_cols`, producing a duplicate/blank `8:00` column alongside `08:00`.
- **Trigger:** An existing CUS history uses one or more single-digit hour headers such as `8:00` or `9:00`.
- **Impact:** The generated output contains duplicate logical time columns, with the raw-formatted column empty and the normalized column holding the values.
- **Correction:** Normalize each header before classifying it as a time column, and compare normalized hour values rather than raw strings.
- **Regression test:** Merge a history with headers `8:00` and `09:00`; assert the output contains only `08:00` and `09:00` once each and that values are preserved.


### R-038 — Tasker OPD and Sat Figures can omit source workbooks or silently zero invalid count cells
- **Classification:** Confirmed report data-completeness defect.
- **Severity:** P1 when the report is used for operational decisions; otherwise P2.
- **Evidence:** `apps/tasker/src/tasker/opd_task/data_extraction.rs:103-116` catches a workbook processing error, logs a warning, and continues to the next file instead of propagating the failure. The caller `opd_task::run()` receives only the partial `HashMap` and exports/emails it whenever at least one file contributed data. In addition, the shared `numeric_cell()` helper converts any non-empty non-numeric cell to `0` (`data_extraction.rs:27-31`) and missing columns also become `0`. OPD Analysis calls `filtered_rows_from_workbook()` with `require_slots_booked=false`, so missing `Total Slot`/`Total Patient Seen` columns can silently generate zero counts. Sat Figures calls the same `extract_slot_totals()` helper with `require_slots_booked=true`, but invalid text in `Total Slot` or `Slots Booked` cells can still silently undercount rows/totals when other valid rows remain.
- **Trigger:** One discovered workbook is corrupt, lacks the `MIS_Report` sheet, has an unreadable range, or is missing a required data column while another workbook is valid; alternatively, a matching report file cannot be enumerated or has an unrecognized date/time filename.
- **Impact:** The final OPD report can be generated and emailed with only a subset of the source workbooks or with silently zeroed counts, without a clear failure status.
- **Correction:** Make discovery and extraction return structured results with skipped-file diagnostics; propagate workbook failures with the path and validate the required columns for each caller, and distinguish genuinely blank numeric cells from non-empty invalid numeric values. If skipping bad workbooks is an intentional business rule, make it explicit in the result and prevent a “complete/success” status when any input was skipped.
- **Regression tests:** Provide two source workbooks where one is valid and one has a malformed/missing required column; assert the task fails or explicitly reports a partial result and does not send the normal success email. Test missing `Total Slot` and `Total Patient Seen` separately, plus a non-empty text value in a numeric count column.


### R-039 — Sat Figures deletes its generated image even when email delivery fails
- **Classification:** Confirmed retry/recovery defect.
- **Severity:** P2.
- **Evidence:** `apps/tasker/src/tasker/sat_figures.rs:235-244` calls `send_email_with_attachments()`, stores the result, unconditionally removes `image_path`, and only then propagates `send_result?`. The image is therefore deleted on both successful and failed email delivery.
- **Trigger:** Outlook/email sending returns an error after the Sat Figures PNG has been generated.
- **Impact:** The attachment needed for manual retry or investigation is deleted even though delivery failed; the user must rerun the report/image generation to recover it.
- **Correction:** Remove the PNG only after a successful send. On failure, preserve the file and include its path in the returned error/log so the user can retry.
- **Regression test:** Inject a failing email sender and assert the PNG remains; inject a successful sender and assert cleanup occurs.


### R-040 — OPD Analysis deletes the generated image even when Outlook sending fails
- **Classification:** Confirmed retry/recovery defect.
- **Severity:** P2.
- **Evidence:** apps/tasker/src/tasker/opd_task/opd_analysis_email.ps1:192-218 creates the JPG, invokes Send-OutlookMail, and in an unconditional finally block removes $imagePath whenever it exists. If the shared Outlook helper throws or Outlook rejects the send, the image is still deleted.
- **Trigger:** OPD workbook processing and image generation succeed, but Outlook delivery fails.
- **Impact:** The generated attachment needed for manual retry or diagnosis is removed even though the email was not sent.
- **Correction:** Preserve the image on failure and remove it only after Send-OutlookMail returns successfully; include the preserved path in the failure diagnostic.
- **Regression test:** Simulate a failed Outlook helper and assert the JPG remains; simulate successful send and assert cleanup occurs.


### R-041 — CRM Open Sohail custom email template can silently omit the entire report
- **Classification:** Confirmed report-delivery correctness defect.
- **Severity:** P2.
- **Evidence:** apps/tasker/src/tasker/crm_open_sohail/reports.rs reads body_template_file when it exists and uses the contents as-is. It then performs body_template.replace("{sections}", &sections_html). If the configured file is empty or does not contain the {sections} placeholder, the generated branch/month tables are not included in the email body; an empty file produces a blank body. No validation or fallback is applied for these cases.
- **Trigger:** Configure body_template_file to an empty file or a template that omits the {sections} placeholder.
- **Impact:** The report generation succeeds, but the email can be blank or omit all report tables.
- **Correction:** Validate that the custom template is non-empty and contains exactly the required {sections} placeholder; otherwise fail before sending or deliberately fall back to the built-in template. Include the path in the validation error.
- **Regression test:** Empty template and missing-placeholder template must not produce a successful blank report; valid template must include all generated sections.



### R-043 — CRM Open Sohail sends an empty email when PowerShell returns a valid empty dataset
- **Classification:** Confirmed empty-result handling defect.
- **Severity:** P2.
- **Evidence:** apps/tasker/src/tasker/crm_open_sohail/mod.rs passes the extracted vector to process_extracted_data and proceeds to reply_all_email without checking whether it is empty. apps/tasker/src/tasker/crm_open_sohail/reports.rs returns an empty string when no datasets are present. Therefore a valid JSON empty array produces a successful but blank email.
- **Trigger:** The PowerShell extraction completes successfully and returns [] because the requested period has no matching data.
- **Impact:** Recipients receive an empty email with no indication that the report completed and found no records.
- **Correction:** Handle the valid-empty case explicitly: either skip sending with a clear “no records” task result or generate a concise no-data message. Keep malformed JSON as an error (R-017).
- **Regression test:** Pass an empty dataset and assert the chosen no-data behavior; assert that no blank email is sent.


### R-044 — Tasker Excel cleanup can terminate an unrelated Excel process when PID discovery falls back to the newest process
- **Classification:** Confirmed process-ownership defect with potential unsaved-work loss.
- **Severity:** P2.
- **Evidence:** apps/tasker/src/tasker/scripts/department_split.ps1:182-187 attempts to map Excel.Application.Hwnd to a process by MainWindowHandle; if no match is found, it falls back to the newest EXCEL process by StartTime. Its finally block at approximately lines 426-430 calls Kill() on that PID. apps/tasker/src/tasker/crm_open_sohail/slicer_extract.ps1:29-34 has a similar fallback to the newest EXCEL process on PID lookup exceptions, then unconditionally calls Stop-Process for that PID in its finally block around lines 381-385.
- **Trigger:** The hidden Excel COM instance's Hwnd cannot be matched to MainWindowHandle (or the lookup throws), and another Excel process is newer or process creation is concurrent.
- **Impact:** Cleanup can kill a user's unrelated Excel session, potentially discarding unsaved workbook changes, or terminate another Tasker's Excel automation process.
- **Correction:** Resolve the PID directly from the COM instance's Hwnd using GetWindowThreadProcessId. Never substitute the newest EXCEL process when ownership cannot be proven. Prefer Excel.Quit() and COM release; only force-kill the exact PID proven to belong to this COM instance.
- **Regression test:** Run Tasker while a separate Excel process holds an unsaved workbook; simulate an Hwnd-to-PID lookup failure and verify cleanup leaves the user's Excel process alive. Test concurrent Tasker Excel automation instances separately.


### R-046 — Sat Figures silently omits matching workbooks whose filename date cannot be parsed
- **Classification:** Confirmed report completeness defect.
- **Severity:** P2.
- **Evidence:** apps/tasker/src/tasker/sat_figures.rs:67-112 scans files matching the Sat Figures source-report prefix, but when report_date_from_filename fails it logs a warning and continues. The selected report list is then returned as if it were complete, and sat_figures::run generates the report/email from only the remaining files. WalkDir enumeration errors are also discarded by filter_map(|entry| entry.ok()).
- **Trigger:** A matching OPD source workbook has a nonstandard/malformed date suffix, or directory traversal fails for one subtree, while other source reports remain valid.
- **Impact:** The Sat Figures output can omit one or more source report dates while still being delivered as a normal report.
- **Correction:** Return structured discovery results that distinguish unrelated files from matching-but-invalid reports. Fail the run or explicitly mark the result partial when a matching report cannot be parsed or enumerated; do not silently report a partial set as complete.
- **Regression test:** Place one valid and one matching-prefix workbook with an invalid date suffix in the download directory; assert the task reports a failure/partial status rather than silently sending the valid subset. Add a WalkDir error fixture where practical.


### R-047 — Runner allows deleting a Registered App that is still referenced by task steps
- **Classification:** Confirmed configuration-integrity defect.
- **Severity:** P2.
- **Evidence:** apps/runner/src/runner/engine/dispatcher/app_commands.rs:28-34 removes the registered app from cfg.registered_apps with retain() and returns success without checking cfg.tasks. Task steps and post-run steps can still contain ActionSpec::ExternalApp entries referencing that app_id; application execution later resolves the ID through the registered-app catalog and fails when it is missing.
- **Trigger:** Delete a Registered App that is used by one or more task steps or post-run steps.
- **Impact:** Existing tasks remain enabled but become unexecutable at the affected step, producing runtime failures after the app has been removed.
- **Correction:** Before deletion, collect all task IDs/names and step locations that reference the app. Reject deletion with that list, or require an explicit confirmed cascade that removes/rewrites those actions and validates the resulting tasks.
- **Regression test:** Create a registered app referenced by a normal step and a post-run step; assert deletion is rejected with both references or that an explicit cascade removes them and leaves all tasks valid.


### R-048 — Runner Registered App IDs can collide when concurrent create requests finish in the same millisecond
- **Classification:** Confirmed identifier uniqueness gap; low-probability functional defect.
- **Severity:** P3.
- **Evidence:** apps/runner/src/runner/gui/handlers.rs:941-946 generates a RegisteredApp ID from SystemTime::now().duration_since(UNIX_EPOCH).as_millis(). apps/runner/src/runner/engine/dispatcher/app_commands.rs:11-14 blindly pushes the app into registered_apps without checking for an existing ID. Two concurrent create requests that reach ID generation in the same millisecond can therefore create duplicate IDs.
- **Impact:** App lookup/update/delete resolves by ID and may target the first matching entry, making the duplicate entry ambiguous or inaccessible.
- **Correction:** Generate IDs with UUID/ULID or another collision-resistant identifier and enforce uniqueness in create_registered_app under the config mutation lock.
- **Regression test:** Submit two concurrent create operations with a deterministic identical ID generator; assert the second is rejected or receives a distinct ID.


### R-049 — Runner scheduler polling interval resets whenever a command arrives
- **Classification:** Confirmed scheduler timing defect.
- **Severity:** P2.
- **Evidence:** apps/runner/src/runner/engine/dispatcher/lifecycle.rs constructs tokio::time::sleep(Duration::from_secs(poll_interval)) directly inside the tokio::select! loop. When rx.recv() wins, the sleep future is dropped; the next loop iteration creates a fresh full-duration sleep. The scheduled-task scan therefore runs only after a full poll interval with no incoming RunnerCommand messages.
- **Trigger:** Runner receives commands more frequently than poll_interval_seconds (for example, repeated manual task actions or configuration commands).
- **Impact:** Scheduled tasks can be delayed beyond their configured polling interval and, under a continuous command stream, starved from being checked at all.
- **Correction:** Create a persistent tokio::time::Interval outside the loop and select on interval.tick(), with an explicit missed-tick policy. Keep command handling responsive without resetting the scheduler clock.
- **Regression test:** Start the scheduler with a short poll interval and a task due soon; send unrelated RunnerCommand messages more frequently than the interval. Assert the scheduled task still runs within the expected bounded delay.


### R-050 — A panicking Runner task worker is never removed from the execution manager's running state
- **Classification:** Confirmed worker-supervision resilience defect.
- **Severity:** P2.
- **Evidence:** apps/runner/src/runner/engine/dispatcher/lifecycle.rs stores each spawned worker JoinHandle in running_tasks and relies exclusively on the worker sending ExecutionManagerCommand::TaskFinished after run_task_inner_at returns. If run_task_inner_at panics, the send is never reached; no JoinHandle monitor observes the panic or sends a completion/failure command. The manager therefore retains the task ID in running_tasks and RunnerStatus.running_task_ids indefinitely.
- **Trigger:** Any Rust panic in run_task_inner_at or a function it awaits.
- **Impact:** The task remains permanently marked as running, future manual/scheduled runs are rejected as duplicates, and the status UI reports a task that is no longer executing.
- **Correction:** Supervise worker JoinHandles and convert join failures/panics into a TaskFinished failure event. Ensure status cleanup happens exactly once for normal completion, panic, and cancellation.
- **Regression test:** Inject a worker future that panics; assert the manager removes the task from running state, records a failure, and permits a subsequent run.


### R-051 — WxCC OAuth callback read timeout is per chunk, not an absolute request deadline
- **Classification:** Confirmed local callback availability defect.
- **Severity:** P2.
- **Evidence:** apps/wxcc_handler/src/wxcc/auth.rs:258-270 wraps each individual stream.read() in a fresh 10-second timeout. The listener accepts only one connection before calling read_callback; it does not return to accept() until that request is complete or fails. The 16 KiB request-size limit bounds bytes but not total elapsed time.
- **Trigger:** Another local process connects to the configured loopback callback port before the browser callback and sends a partial HTTP request slowly, keeping each read under ten seconds.
- **Impact:** The OAuth flow remains occupied by the incomplete connection and cannot accept the legitimate browser callback; the flow may remain stalled for an arbitrarily long period.
- **Correction:** Apply one absolute deadline to the entire callback request (including header read), or track a single deadline and use the remaining duration for each read. Optionally reject unexpected remote endpoints/requests before accepting a second connection.
- **Regression test:** Use a local TCP client that sends one byte just before each per-read timeout; assert the callback reader exits at the absolute deadline and the OAuth flow can be retried.


### R-052 — Tasker CRM Open Sohail ReplyAll can attach the report to the wrong Outlook conversation
- **Classification:** Confirmed message-selection correctness gap; impact depends on duplicate matching messages.
- **Severity:** P2.
- **Evidence:** apps/tasker/src/tasker/email/outlook_mail.ps1:27-42 sorts the entire Inbox/Sent Items folder by ReceivedTime/SentOn descending and returns the first message whose subject merely starts with SubjectPrefix and whose sender matches SenderAccount. It does not match an EntryID/InternetMessageId, exact subject, attachment identity, recipient, or report date. The CRM Open Sohail caller supplies only SenderAccount and SubjectPrefix to the shared ReplyAll helper.
- **Trigger:** More than one message in Inbox or Sent Items matches the same sender and subject prefix, and the report being processed is not the newest matching message.
- **Impact:** The report can be sent as a ReplyAll to a different conversation, exposing report content to recipients of the wrong thread and failing to reply to the intended source message.
- **Correction:** Carry the source Outlook message's stable EntryID/StoreID or InternetMessageId through the workflow and reply to that exact item. If the source identity is unavailable, require a unique exact-match selection and fail on ambiguity rather than silently choosing the newest prefix match.
- **Regression test:** Seed two messages with the same sender and subject prefix but different EntryIDs/recipients; assert the workflow replies only to the source message identifier and rejects ambiguous prefix-only selection.



### R-053 — Runner advances scheduled tasks before atomic queue admission is confirmed
- **Classification:** Confirmed scheduling race / false-success defect.
- **Severity:** P2.
- **Evidence:** apps/runner/src/runner/engine/dispatcher/task_commands.rs:40-69 (run_due_tasks) advances each due task's next_run inside modify_config before sending ExecutionManagerCommand::QueueTask. The manager performs the authoritative duplicate check later, but this path uses the unacknowledged QueueTask variant. The same pattern exists in run_task_by_id around lines 190-229: it advances last_run_at/next_run before QueueTask admission, relying on a status snapshot that can become stale. In contrast, run_all_tasks_now and run_task_by_id_confirmed use QueueTaskWithReply and update config only after admission is confirmed.
- **Trigger:** The execution-manager queue rejects a due task because it became queued/running after the caller's status snapshot, or the queue channel closes after the schedule has been advanced.
- **Impact:** A scheduled occurrence can be marked as handled and its next_run advanced even though no execution was admitted; the occurrence is lost without a clear scheduler error.
- **Correction:** Use the acknowledged QueueTaskWithReply path for scheduled admissions too. Commit last_run_at/next_run only after the execution manager confirms admission, or use a reservation/transaction protocol that atomically couples admission and schedule advancement.
- **Regression test:** Race two queue requests for the same due task and simulate queue-channel closure; assert the schedule advances only for an admitted execution and rejected requests remain due or produce an explicit error.


### R-054 — OPD history parser silently interprets ambiguous DD/MM dates as MM/DD
- **Classification:** Confirmed date-interpretation ambiguity; impact depends on the legacy CUS date convention.
- **Severity:** P2.
- **Evidence:** apps/tasker/src/tasker/opd_task/csv_history.rs:14-19 tries date formats in this order: YYYY-MM-DD, MM/DD/YYYY, then DD/MM/YYYY. For any date where both the first and second numeric components are 1–12 (for example 04/05/2026), the MM/DD parser succeeds first, so the DD/MM parser is never attempted. The resulting date is used to merge historical rows and determine the latest archived date.
- **Trigger:** A legacy CUS history uses DD/MM/YYYY and contains an ambiguous date such as 04/05/2026.
- **Impact:** Historical rows can be assigned to the wrong day/month, causing incorrect aggregation, duplicate dates, or skipped source data around the incremental processing boundary.
- **Correction:** Make the legacy date convention explicit in configuration or migrate legacy dates to ISO-8601 before merging. If format cannot be determined reliably, reject ambiguous values rather than guessing.
- **Regression test:** Test 04/05/2026 under both configured conventions and assert it maps to the expected date; verify ISO-8601 output remains unambiguous.


### R-055 — Tasker Users Export concatenates multiple latest CSV files without removing repeated headers
- **Classification:** Confirmed multi-file merge defect for the supported multiple-file path.
- **Severity:** P2.
- **Evidence:** apps/tasker/src/tasker/users_export.rs:28-45 selects every users CSV whose modified timestamp equals the latest timestamp. In run(), lines 291-299 read each selected file and append its complete bytes directly to combined_bytes before creating one CSV reader. Only the first header is consumed by the subsequent CSV reader; headers from later files are treated as ordinary user records.
- **Trigger:** Two or more users CSV files share the latest modified timestamp and are selected together.
- **Impact:** The combined export can contain bogus user rows made from repeated header lines, potentially assigning default Teams/department values to those rows.
- **Correction:** Parse each source file independently, validate matching headers, and append only data records; alternatively strip the header from every file after the first while preserving proper record boundaries.
- **Regression test:** Create two selected users CSV files with identical modification timestamps and different user rows; assert the combined result contains exactly the two users and no repeated header record.


### R-056 — CRM Manager parallel pagination launches every remaining page without a concurrency cap
- **Classification:** Confirmed resource/rate-limit risk in the pagination implementation.
- **Severity:** P2.
- **Evidence:** apps/crm/src/crm/gui_fetcher.rs:2148-2180 permits up to MAX_PAGES pages (10,000) and passes every remaining page future to futures_util::future::try_join_all. This polls all requests concurrently; there is no semaphore or bounded buffer around the page fetches.
- **Trigger:** A large CRM result set reports a high page count, or the API returns an unexpectedly large total.
- **Impact:** CRM Manager can create thousands of simultaneous HTTP requests, exhausting local sockets/tasks, overwhelming the CRM API, and causing 429/502 failures that fail the entire pagination operation.
- **Correction:** Preserve parallel page retrieval but use a bounded concurrency window (for example, a small configurable limit) and retain deterministic page ordering, total-count validation, and deduplication.
- **Regression test:** Mock a multi-page result larger than the concurrency limit; assert all pages are eventually fetched, maximum in-flight requests never exceeds the configured cap, and records remain complete and ordered.


### R-057 — CRM Manager hides Webex directory data when the independent WxCC inventory request fails
- **Classification:** Confirmed partial-availability defect.
- **Severity:** P2.
- **Evidence:** apps/runner/src/runner/assets/js/crm-manager.js:738-749 loads /api/webex/users and /api/wxcc/inventory using one Promise.all. State assignment occurs only after both promises resolve. If either request fails (for example, a WxCC 403/502 while Webex directory access is healthy), the catch path reports one tab-level error and neither result is committed to the UI.
- **Trigger:** One service is available and the other is unavailable or lacks the required scope.
- **Impact:** A temporary WxCC API failure prevents the user from seeing otherwise successfully loaded Webex identities; conversely, a Webex directory failure hides a valid WxCC inventory.
- **Correction:** Load the two sources independently with Promise.allSettled or separate status/error states. Preserve successful data and disable only actions/columns that depend on the failed source.
- **Regression test:** Mock Webex users success plus WxCC inventory failure, then the reverse; assert the successful dataset remains visible and the failed source has a clear independent error.


### R-058 — CRM Manager hides Assignment Rules and Facebook Forms when master-menu enrichment fails
- **Classification:** Confirmed partial-availability defect.
- **Severity:** P2.
- **Evidence:** apps/runner/src/runner/assets/js/crm-manager.js:723-733 loads the primary Assignment Rules/Facebook Forms endpoint and ensureMasterMenus() in a shared Promise.all. The primary rows are assigned only after both promises resolve. A master-menu failure therefore prevents successfully fetched rules/forms from being displayed.
- **Trigger:** The rules/forms endpoint succeeds but the independent master-menu lookup request fails or times out.
- **Impact:** Users cannot view or work with existing rules/forms because auxiliary lookup data is unavailable, even though the primary data request succeeded.
- **Correction:** Preserve primary rows independently and surface the lookup failure separately. Disable only operations that truly require the missing lookup values.
- **Regression test:** Mock a successful rules/forms response and a failed master-menu response; assert the records still render and the auxiliary lookup state shows an error.




### R-059 — CRM signed-URL downloads are not validated as CSV, and Base64 ingestion does not validate headers
- **Classification:** Confirmed download/data-validation gap.
- **Severity:** P2.
- **Evidence:** In apps/crm/src/crm/downloader.rs:45-133, the signed-URL path checks only HTTP success, streams all response bytes to a temporary file, renames it to the final .csv path, logs outcome success, and returns Ok(filename). It does not reject zero-byte files or parse the body as CSV. The Base64 path does validate UTF-8 and CSV record structure with `flexible(false)` and rejects record parse errors, but it ignores errors from `rdr.headers()` and never requires a non-empty header row or validates report-specific required columns. It then writes directly to the final path with `tokio::fs::write` rather than publishing via an atomic temporary-file rename.
- **Trigger:** The signed URL returns HTTP 200 with an empty body, HTML/JSON error page, or malformed CSV; or a Base64 payload contains an empty/malformed/wrong-schema header with otherwise structurally consistent records.
- **Impact:** CRM can report a successful signed-URL download of invalid content, or accept a Base64 CSV with no usable/expected header. Tasker may fail later or process a file with an unexpected schema, separating the source failure from the downstream report failure.
- **Correction:** Validate signed-URL responses as non-empty CSV before final rename. For Base64, propagate header parsing errors, require a non-empty header row, validate report-specific required columns, and write to a temporary file followed by atomic rename after validation.
- **Regression test:** Mock 200 empty, 200 text/html, 200 JSON, malformed CSV, empty headers, wrong headers, and valid CSV; only valid report-specific CSV should be published and reported as successful.


### CI-010 — Auto-format commit cannot push changes to a fork-originated PR branch
- **Classification:** Confirmed CI correctness limitation for fork PRs that require formatting changes.
- **Severity:** P2.
- **Evidence:** .github/workflows/test.yml format job checks out the PR head repository/ref, runs cargo fmt, and attempts to push formatting changes back to that head branch. GitHub restricts the base repository GITHUB_TOKEN to read-only for fork-originated pull_request workflows, so the push step cannot update the fork branch even though the job requests contents: write.
- **Trigger:** A fork PR contains Rust formatting differences and the formatter attempts to push the modified files.
- **Impact:** The format job fails on the push step, which can block downstream jobs and the PR Quality Gate even though the formatting itself succeeded.
- **Correction:** Either make formatting validation check-only for all PRs and provide a separate maintainer-approved formatting action, or handle fork PRs with a non-mutating check and report the required formatting changes. Preserve the current auto-format behavior for same-repository PRs only if that is the intended policy.
- **Regression test:** Open a fork PR with a deliberately unformatted Rust file; assert the workflow reports a clear formatting failure/check without failing on an impossible push attempt.


### CI-011 — Validation jobs check out a mutable PR branch name instead of the triggering commit
- **Classification:** Confirmed CI snapshot-consistency defect.
- **Severity:** P2.
- **Evidence:** .github/workflows/test.yml:181-186, 216-221, 247-250, and 269-272 set checkout ref to github.event.pull_request.head.ref (the branch name) for Clippy, Rust tests, JavaScript validation, and PowerShell validation. The branch can move after the workflow event was created, and different jobs can resolve it at different times. These jobs therefore do not necessarily validate the exact commit that triggered the run; they also test the head branch rather than GitHub's synthetic PR merge commit.
- **Trigger:** A new commit is pushed to the PR branch while a workflow run is queued or while its jobs are starting.
- **Impact:** Checks can validate a different snapshot from the commit SHA associated with the check run, and separate jobs in one workflow may test different source revisions. Base-branch integration conflicts may also go undetected.
- **Correction:** Pin all validation jobs to an immutable SHA. Prefer the PR event's merge commit SHA (github.sha) so the workflow validates the merged result against the current base; if the workflow intentionally tests only the head, use head.sha. Keep any auto-format mutation separate and pass its resulting immutable commit SHA explicitly to downstream jobs.
- **Regression test:** Push a second commit while the first PR workflow is queued; assert every validation job checks out the same immutable commit SHA recorded for that run.


### R-060 — Updater diagnostic ZIP verification loads each full source and archived file into memory
- **Classification:** Confirmed resource-exhaustion/reliability defect for large log files.
- **Severity:** P2.
- **Evidence:** apps/crm_updater/src/crm_updater/logs.rs:104-119 verifies every archive entry by reading the complete ZIP entry into archived_bytes with read_to_end(), then reads the complete source file into source_bytes with fs::read(), and compares the two Vec values. The collection includes recursive application .log files and debug HTML/JSON snapshots, with no per-file or total size cap. apps/crm_updater/src/main.rs invokes this collection before the update pipeline in the default run_all path and aborts when collection returns an error.
- **Trigger:** One or more application logs/diagnostic snapshots are large enough that holding both copies of the largest file (plus archive/runtime buffers) exceeds available memory.
- **Impact:** CRM Updater can exhaust memory or terminate during diagnostic collection, preventing the subsequent update pipeline from running.
- **Correction:** Verify archive entries using streaming hashes or chunk-by-chunk comparison instead of two full Vec allocations. Consider a bounded total archive size and report an explicit skip/failure for oversized diagnostic files.
- **Regression test:** Verify a large synthetic log file with bounded memory usage; assert the archive is still byte-identical and the update pipeline is not blocked by a memory spike.



### R-061 — Updater deletes active application log files before stopping the applications
- **Classification:** Confirmed log-loss/update-pipeline coupling defect.
- **Severity:** P2.
- **Evidence:** apps/crm_updater/src/crm_updater/logs.rs:190-205 collects root-level .log files from each application directory, including the currently active logs. process_and_collect_logs() then removes every collected original after archive verification (approximately lines 45-67). The default updater run performs this log collection before process_update_pipeline() (apps/crm_updater/src/main.rs:101-106), while the applications have not yet been stopped. Shared logging setup in src/utils.rs:214-228 uses tracing_appender::rolling::never and holds a WorkerGuard/file writer open for the process lifetime; most apps use this non-reopening writer, while Runner has a special ReopenLogFile path.
- **Trigger:** Default updater run while CRM, Tasker, YASWEB, WxCC Handler, or CRM Updater is still writing to its root-level log file.
- **Impact:** On Windows, deletion of an open log may fail, which currently aborts the updater before the update phase; if deletion succeeds, the existing writer can continue writing to a file that no longer has a directory entry, so logs produced after the snapshot—including update failures—may be lost. Runner's special reopen behavior does not protect the other applications.
- **Correction:** Do not delete active log files during the pre-update collection phase. Copy/verify them and retain originals, or rotate/close the logging writer before deleting. Cleanup failures must not block the update once a valid archive exists.
- **Regression test:** Run updater log collection while a second process continuously writes to its log file; assert the update phase proceeds, the original active log remains writable/visible, and log entries written after the archive snapshot are preserved in a new file.


### R-062 — Updater diagnostic ZIP archives have no retention or size-based cleanup
- **Classification:** Confirmed disk-growth reliability issue.
- **Severity:** P2.
- **Evidence:** apps/crm_updater/src/crm_updater/logs.rs:22-44 creates a new uniquely named diagnostics_YYYYMMDD_HHMMSS[_n].zip under collected_logs for every collection run. The module never enumerates or removes older archives, and the collection source filter does not include or rotate existing archives. md/CRM_UPDATER.md documents that archives remain local and are not emailed.
- **Trigger:** Repeated normal updater/log-collection runs over weeks or months.
- **Impact:** Diagnostic archives accumulate without bound and can eventually consume the application drive, potentially affecting log writes and update staging.
- **Correction:** Add an explicit retention policy (age and/or total-size cap), preserve the newest archives, and log which older archives are removed. Make the retention default conservative and configurable if operators need long-term retention.
- **Regression test:** Seed archives older than the configured retention and a set within retention; run collection and assert only eligible old archives are removed while the newest archives remain.


### R-063 — Runner inserts external-app manifest fields into dynamic HTML without escaping
- **Classification:** Confirmed output-encoding/UI integrity defect; security impact depends on the trust boundary of registered app executables.
- **Severity:** P2.
- **Evidence:** apps/runner/src/runner/assets/js/forms.js:1015-1103 constructs argument-form markup using template strings and inserts manifest-provided arg.name, arg.description, option labels/values, and depends_on values directly into HTML text and attributes. These fields are not passed through an HTML text/attribute escaping function before assignment to innerHTML. The same file also interpolates API-returned data.error, scheduled_at_formatted, period_start, and period_end into innerHTML in the live task preview around lines 1303-1321.
- **Trigger:** A registered app manifest contains quotes, angle brackets, ampersands, or markup in an argument name, description, option, or dependency value.
- **Impact:** Legitimate metadata can break the argument form; if manifest or preview response content is not fully trusted, it can inject markup or script into the local Runner GUI.
- **Correction:** Build DOM nodes with textContent/setAttribute rather than HTML concatenation for manifest and preview values, or apply context-appropriate escaping to every dynamic text and attribute value. Do not treat URL/attribute escaping as interchangeable with text escaping.
- **Regression test:** Supply manifest fields and preview error/period values containing quotes, ampersands, angle brackets, and script-like text; assert they render literally and do not create additional elements/attributes or execute script.


### R-064 — Updater rollback tests inspect PowerShell source text instead of executing the update lifecycle
- **Classification:** Confirmed test-coverage gap, not a demonstrated runtime defect.
- **Severity:** P2 verification gap.
- **Evidence:** The tests in apps/crm_updater/src/crm_updater/update.rs named update_script_preflights_replacements_before_stopping_apps and update_script_stages_verifies_and_rolls_back_partial_replacements assert script substrings/order and textual presence of rollback commands. They do not execute apply_update.ps1 or assert actual file contents, process states, restart outcomes, or rollback behavior after a controlled failure.
- **Impact:** The tests can pass while PowerShell runtime behavior is broken by syntax, quoting, filesystem semantics, process timing, or a failure path that is textually present but not actually reached.
- **Correction:** Add Windows integration tests that run the script against temporary directories and controlled dummy executables/processes. Assert file hashes, backup restoration, process stop/restart state, and behavior when a later replacement or restart fails. Keep source-contract tests as fast supplemental checks, not the only rollback verification.
- **Regression test:** Execute the update script in a disposable test environment, force failure after the first replacement and during restart, and verify the exact on-disk binaries and process state.


### R-065 — Tasker Department Split corrupts extended UNC paths when normalizing paths for Excel
- **Classification:** Confirmed network-path compatibility defect.
- **Severity:** P2 when configured paths are on a network share; otherwise not applicable.
- **Evidence:** apps/tasker/src/tasker/department_split.rs:9-10 strips the generic `\\?\` prefix from every extended Windows path. For an extended UNC path such as `\\?\UNC\server\share\report.xlsx`, this produces `UNC\server\share\report.xlsx` rather than a valid UNC path beginning with `\\server\share`. The function is applied to canonicalized dashboard and output-directory paths at approximately lines 80 and 95; Windows canonicalization can return the extended UNC form for network shares.
- **Trigger:** Department Split is configured to read or write files on a UNC/network share.
- **Impact:** Excel/PowerShell receives an invalid path and cannot open the dashboard or write the split output, despite the original network path being valid.
- **Correction:** Handle extended UNC paths separately: convert `\\?\UNC\server\share\...` to `\\server\share\...`; retain the current stripping behavior only for extended drive-letter paths such as `\\?\C:\...`.
- **Regression test:** Add tests for drive-letter extended paths, ordinary UNC paths, and extended UNC paths; assert all normalize to valid Excel-compatible paths.


### R-066 — WxCC inventory uses all-or-nothing fetching across seven independent resource endpoints
- **Classification:** Confirmed partial-availability defect.
- **Severity:** P2.
- **Evidence:** apps/wxcc_handler/src/wxcc/data.rs:1170-1178 uses tokio::try_join! for sites, teams, skill profiles, users, queues, agent profiles, and multimedia profiles. A single endpoint error immediately returns Err and discards every other successful result; the function only builds the inventory JSON after all seven succeed.
- **Trigger:** Any one resource endpoint returns a transient 502/5xx, 403 due to a narrower permission scope, or another request error while the other six endpoints are healthy.
- **Impact:** CRM Manager loses the entire WxCC inventory even when most of the required data was fetched successfully; this compounds the UI-level Promise.all coupling documented in R-057.
- **Correction:** Fetch independent resources with join!/per-resource Result handling and return partial data with explicit per-resource errors. Mark dependent provisioning/edit actions unavailable when a required catalog is missing, but keep unrelated users/sites/teams data visible.
- **Regression test:** Mock six successful resource endpoints and one 502/403; assert successful resources are returned and only the failed resource is marked unavailable.


### R-067 — Webex SCIM pagination stops after a short page even when totalResults says more users remain
- **Classification:** Confirmed pagination data-loss defect.
- **Severity:** P2.
- **Evidence:** apps/wxcc_handler/src/wxcc/data.rs:1525-1540 returns immediately when `count < PAGE_SIZE`, even if the response includes `totalResults` greater than the number of users collected. The code already reads `totalResults`, but the short-page condition takes precedence.
- **Trigger:** Webex SCIM returns fewer than the requested 100 resources on a page while `totalResults` indicates additional resources exist (for example, the service caps the effective page size below 100).
- **Impact:** The Webex directory inventory is truncated to the first short page; subsequent users are never fetched or displayed.
- **Correction:** When `totalResults` is present, use it as the authoritative termination condition and continue with `startIndex += count` until the total is reached or an empty page is returned. Use `count < PAGE_SIZE` only when totalResults is absent.
- **Regression test:** Mock a first page with 50 resources, `count=100`, and `totalResults=250`; assert the client requests subsequent pages and returns all 250 users.


### R-068 — Webex SCIM user pages are fetched sequentially despite a known total count
- **Classification:** Confirmed pagination performance/requirements gap, not a data-integrity defect by itself.
- **Severity:** P2 performance improvement.
- **Evidence:** apps/wxcc_handler/src/wxcc/data.rs:1490-1540 uses a sequential loop that awaits each SCIM page before calculating and requesting the next startIndex. The response provides totalResults, and the page size is known or can be derived from the first response, so the remaining offset pages can be scheduled concurrently with a bounded in-flight limit.
- **Trigger:** Organizations with multiple pages of Webex users.
- **Impact:** Total inventory latency grows approximately linearly with page count and network round-trip time, contrary to the project's stated preference to fetch independently addressable pages concurrently.
- **Correction:** Fetch the first page to determine totalResults/effective page size, then fetch remaining startIndex pages concurrently with a bounded concurrency window. Preserve R-067's rule that totalResults is authoritative and merge pages in startIndex order.
- **Regression test:** Mock a multi-page SCIM directory with delayed responses; assert pages overlap in flight, the configured concurrency limit is respected, and all users are returned in deterministic order.


### R-069 — WxCC edit modal keeps the previous user's form active when loading the next user's details fails
- **Classification:** Confirmed UI data-integrity defect.
- **Severity:** P2.
- **Evidence:** apps/runner/src/runner/assets/js/crm-manager.js:1615-1638 sets wxccEditOpen=true and starts loading the selected user's full details, but does not clear wxccEditForm before the request. On failure, the catch only sets operationError; the previous form and user_id remain. In apps/runner/src/runner/gui/templates.rs:1721-1763, the form becomes visible again when wxccEditLoading is false, and Save Assignments is not disabled by operationError or a failed-load state.
- **Trigger:** Successfully open user A's edit form, then open user B whose detail request fails with 403/502/timeout.
- **Impact:** The modal displays stale user A assignments after the failed attempt to edit B. The user can still submit and update A while believing they are editing B.
- **Correction:** Clear the form at the start of each open, retain the requested target ID separately, and keep the form hidden/Save disabled unless details for that exact target were loaded successfully. Clear stale operation errors only after a successful load.
- **Regression test:** Load A successfully, then force B's detail request to fail; assert the modal has no saveable form and that saveWxccUser cannot issue a mutation for A.


### R-070 — CRM bulk call workflow loses successful step results when a later step fails
- **Classification:** Confirmed partial-success reporting defect.
- **Severity:** P2.
- **Evidence:** apps/crm/src/crm/gui_fetcher.rs:690-775 performs contact creation/linking first, then event creation. Each API call uses `?`, so if the contact link PATCH succeeds but the later event POST fails, process_bulk_crm_call returns Err and discards the already-established `linked=true` state. bulk_update_crm_calls then counts the call only as failed and does not increment `linked` or report which step succeeded.
- **Trigger:** The contact lookup/create/link step succeeds, but event creation fails due to a transient CRM API error or validation response.
- **Impact:** The bulk result falsely implies the entire call operation failed and hides a successful contact link. Operators may retry without knowing which changes already committed, and the summary counters under-report completed work.
- **Correction:** Return a structured per-call result with independent contact_created/contact_linked/event_created flags and step-specific errors. Preserve successful earlier-step outcomes when a later dependent step fails; make retries explicitly idempotent.
- **Regression test:** Mock contact link success followed by event POST failure; assert the result reports linked=true and event_created=false with an event-specific error, and the aggregate counts reflect the partial success.


### R-071 — CRM Manager's merged Webex/WxCC user list drops WxCC agents without a matching Webex email
- **Classification:** Confirmed user-inventory completeness defect.
- **Severity:** P2.
- **Evidence:** apps/runner/src/runner/assets/js/crm-manager.js:224-255 builds webexUsersWithAgentData by iterating only this.webexUsers and looking up a WxCC agent by normalized email. For each Webex identity it considers only the primary email or first email entry, not every address in identity.emails. When no matching email is found, it returns the Webex identity unchanged; it never appends unmatched WxCC agents from this.wxccUsers collection.
- **Trigger:** A WxCC user has no email, a different email from the Webex identity, or no corresponding Webex organization identity.
- **Impact:** The WxCC user is absent from the Users & Agents table and cannot be inspected, edited, suspended, or otherwise managed through the CRM Manager UI.
- **Correction:** Build a full outer join: preserve all Webex identities, merge matching WxCC agents using stable identifiers where possible, and append unmatched WxCC users as WxCC-only rows. Keep the source identity and WxCC ID distinct.
- **Regression test:** Provide two Webex users and three WxCC agents, including one unmatched agent and one with a missing email; assert four rows are rendered (one merged pair plus three unmatched rows) and all five source records are represented exactly once.



### R-072 — CRM Manager exposes WxCC actions that send a Webex identity ID when no WxCC agent exists
- **Classification:** Confirmed UI action/identifier mismatch.
- **Severity:** P2.
- **Evidence:** apps/runner/src/runner/assets/js/crm-manager.js:231-237 returns a Webex identity unchanged when no WxCC agent matches it, so the row has no wxccUserId. openUserDetails(), openWxccEdit(), and setWxccUserStatus() fall back to `user.id || user.userId` when wxccUserId is absent. The template in apps/runner/src/runner/gui/templates.rs shows Details, Edit, and Enable/Disable CC actions for every Webex row; only Suspend User is correctly guarded by `x-show="user.wxccUserId"`. The backend routes expect a WxCC user ID.
- **Trigger:** A Webex organization identity has no matching WxCC agent record and the user clicks Details, Edit, or Enable/Disable CC.
- **Impact:** The UI sends a Webex SCIM identity ID to a WxCC endpoint. The action fails or, in the unlikely event of an ID collision, can target an unrelated WxCC resource. The Edit failure can also expose the stale-form issue in R-069.
- **Correction:** Guard all WxCC-only actions on the presence of wxccUserId. For Webex-only rows, provide a Webex-specific details/edit flow or hide those actions. Never substitute an ID from a different identity system.
- **Regression test:** Provide a Webex-only identity with no wxccUserId; assert WxCC Details/Edit/CC actions are unavailable and no `/api/wxcc/users/{webexId}` request can be issued.


### R-073 — CRM Users Updated column/filter prefers the agent-profile timestamp over the CRM user timestamp
- **Classification:** Confirmed date-field precedence inconsistency; whether the displayed semantic is wrong should be aligned with the CRM Users column contract.
- **Severity:** P2 if Updated is intended to represent the CRM user record's updated_at.
- **Evidence:** apps/runner/src/runner/assets/js/crm-manager.js:345-347 computes the Updated date filter from `profile.updated_at || record.updated_at || record.created_at`. The sort value at approximately line 378 uses the same agent-profile-first precedence. If an agent profile has any updated_at value, a newer CRM user record.updated_at is ignored.
- **Trigger:** A CRM user has an agent profile whose updated_at is older than the CRM user record's updated_at.
- **Impact:** The Updated column, sorting, and Updated From/To filters can show/classify the user using the older agent-profile timestamp, hiding a recently updated CRM user from the selected date range.
- **Correction:** Confirm the column contract. If it is CRM user Updated, use record.updated_at. If it is intended to show the latest change across both records, compare both timestamps and use the maximum; otherwise expose separate CRM User Updated and Agent Profile Updated fields.
- **Regression test:** Provide a user record updated yesterday and an agent profile updated last month; assert the chosen documented semantics are reflected consistently in display, sorting, and date filters.


### R-074 — CRM Users Updated From date is parsed as UTC while Updated To is parsed as local time
- **Classification:** Confirmed timezone-boundary filter defect.
- **Severity:** P2.
- **Evidence:** apps/runner/src/runner/assets/js/crm-manager.js:345-347 compares `updated` against `Date.parse(this.userUpdatedFrom)` for the start date, but uses `Date.parse(this.userUpdatedTo + "T23:59:59")` for the end date. JavaScript parses a date-only ISO string (`YYYY-MM-DD`) as UTC, while a date-time string without an offset is interpreted in the browser's local timezone.
- **Trigger:** A CRM user is updated during the first local hours of the selected Updated From date in a non-UTC timezone.
- **Impact:** The start boundary is shifted relative to the local end boundary, so records updated near local midnight can be incorrectly excluded or included in the selected date range.
- **Correction:** Parse both boundaries using one explicit timezone policy. For browser-local filters, construct both local midnight and local end-of-day dates from numeric components; alternatively compare normalized date strings in the intended timezone.
- **Regression test:** In a non-UTC test timezone, include records just after local midnight and just before local end-of-day; assert both boundaries include the intended local calendar date.


### R-075 — CRM bulk user update hides successful user changes when the agent-profile step fails
- **Classification:** Confirmed partial-success reporting defect.
- **Severity:** P2.
- **Evidence:** apps/crm/src/main.rs:447-492 executes `update_crm_user()` and `update_crm_agent_profile()` as independent sequential operations, but increments `updated` only when the combined `errors` vector is empty. If the CRM user update succeeds and the agent-profile update fails, the result reports the whole user as failed and does not expose that the CRM user fields were already committed.
- **Trigger:** A bulk item contains both user_update and agent_profile_update; the first API call succeeds and the second fails.
- **Impact:** The bulk result under-reports committed changes and does not tell the operator which part succeeded, making retries and reconciliation ambiguous.
- **Correction:** Return per-step outcomes (user_updated, agent_profile_updated) and aggregate counts separately. Preserve successful step results when a later step fails, and make retry behavior idempotent.
- **Regression test:** Mock user update success and agent-profile update failure; assert the result reports user_updated=true, agent_profile_updated=false, and aggregate counts reflect the partial success.


### R-077 — CRM Manager renders the complete filtered dataset into the DOM without row virtualization
- **Classification:** Confirmed UI scalability gap.
- **Severity:** P2 performance improvement for large datasets.
- **Evidence:** apps/runner/src/runner/gui/templates.rs renders users and record tables with Alpine `x-for` loops over `visibleUsers`/`visibleRecords` and other full filtered arrays. The backend deliberately loads all pages, and the UI has no server-side pagination or virtual scrolling layer; every matching row becomes a DOM subtree at once.
- **Trigger:** Large CRM organizations or broad date filters return thousands to tens of thousands of users/tickets/leads/calls.
- **Impact:** Large DOM trees increase memory use, layout/reflow cost, filter/sort latency, and can freeze the Runner GUI even though the API requests complete successfully.
- **Correction:** Preserve the full in-memory dataset and record counts, but render only the visible viewport using row virtualization or a client-side paginated view. Keep sorting/filtering over the full dataset and ensure export still includes all filtered rows.
- **Regression test:** Load a synthetic 20,000-row dataset; assert the DOM contains only a bounded viewport plus overscan, filtering/sorting remains correct, and CSV export includes all matching records.

