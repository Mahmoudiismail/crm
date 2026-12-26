## Classification correction — user direction

The user reviewed the initial observations and explicitly rejected treating the following design choices as risks/findings merely because they exist: plaintext configuration persistence for selected credentials, HTML diagnostic snapshots, updater staging/authenticity design, and the formatter job's write permission. These entries are withdrawn as confirmed findings pending evidence of a concrete defect or a violated project requirement. They must not appear in the final confirmed-findings list solely on the basis of the earlier observations.

In particular:
- YASWEB HTML diagnostics are an existing documented operational option; `md/PRODUCTION_READINESS.md` already explains that snapshots can contain sensitive business/personal data and documents how to disable them. This is not, by itself, a code defect.
- CRM's `remember_secrets` compatibility behavior is documented. Existing explicit configuration is preserved; newly generated/missing settings default to opt-out. Do not classify this as a defect without a demonstrated violation of the agreed deployment policy.
- WXCC/YASWEB configuration persistence must be assessed against intended product behavior and actual access boundaries, not automatically labelled a vulnerability.
- Updater package authenticity is an existing documented production-readiness decision. It is not to be re-labelled as a newly discovered code defect unless the user asks for a release-security assessment or evidence shows a concrete breach of an accepted requirement.
- Updater staging observations require a reproducible functional failure before they can be retained as a defect.
- Formatter write permissions are an intentional workflow capability unless a concrete exploit path or unwanted branch mutation is demonstrated. No finding is retained solely because the permission is present.

The final audit will distinguish confirmed functional defects, accepted design decisions, documented operational constraints, optional improvements, and unverified hypotheses. Severity labels will only be assigned to confirmed findings.

## PR Quality Gate scope decision

The user confirmed that the PR Quality Gate must run on every PR targeting `main`, including documentation-only changes. See `md/plans/pr_quality_gate_every_pr_scope.md` for the implementation decision and verification matrix.

# Full Repository Code Review — Findings

## Review status
- **Status:** In progress; this is an evidence-based interim findings register, not a claim that every source file has been fully reviewed.
- **Baseline:** `main` at `95a12932a2ef65e1cc3b92ec9ee075570fa3f31a`.
- **Repository inventory:** 360 tracked files; 181 Rust/JavaScript/PowerShell source files; 45 test-related paths; six application packages plus the shared `crm_tool` package.
- **Review method:** current-source inspection, repository-wide file inventory, targeted searches for process/async/filesystem/error/security patterns, review of current workflows and historical audit records. Historical findings are revalidated rather than copied forward.
- **Open PR overlap:** PR #555 is open and contains proposed fixes for shared diagnostics redaction/locking, pagination, and updater rollback. Its proposed changes are not part of the baseline `main` reviewed here. Avoid duplicating those changes; verify its final diff and CI before disposition.

Severity:
- **P0:** critical security exposure, material data loss/corruption, or critical false-success.
- **P1:** high-impact security, correctness, or reliability defect.
- **P2:** meaningful reliability, resource, maintainability, or verification gap.
- **P3:** low-risk hardening or cleanup.

## Confirmed findings on the reviewed main baseline

### R-001 — WXCC OAuth credentials and tokens are persisted as plaintext
- **Severity:** P1
- **Evidence:** `apps/wxcc_handler/src/wxcc/config.rs:5-22` serializes `client_secret`, `access_token`, and `refresh_token` as ordinary fields. `load()` uses `load_or_create_config` and `save()` serializes the entire struct to JSON before calling `atomic_write` (approximately lines 78-82 and 130-139).
- **Scenario:** Anyone able to read the WXCC config file or a backup can recover the OAuth client secret and long-lived refresh token.
- **Impact:** Credential compromise and persistent API access. Custom Debug redaction does not protect serialized config at rest.
- **Recommended fix:** Store secrets/tokens in Windows DPAPI (following the existing CRM token-store pattern); keep non-secret settings in JSON. Preserve migration compatibility and avoid deleting old credentials until successful DPAPI migration.
- **Required tests:** Windows behavioral round-trip using DPAPI; confirm plaintext JSON omits secret/token values; migration and corrupted-cache behavior; verify Debug and error logs remain redacted.

### R-002 — YASWEB password is serialized into its JSON configuration
- **Severity:** P1
- **Evidence:** `apps/yasweb/src/yasweb/config.rs:260-271` derives Serialize/Deserialize and includes `password: Option<String>`; it is not skipped or encrypted when populated.
- **Scenario:** A configured YASWEB password is written to the normal configuration JSON and can be read by any principal with access to that file or its backups.
- **Impact:** Exposure of a portal account credential at rest. Debug redaction, if present, does not change serialized storage.
- **Recommended fix:** Move the password into DPAPI-backed secret storage, retaining the current JSON field only as a migration input and removing it after a successful migration.
- **Required tests:** Windows migration/round-trip and proof that the persisted JSON contains no plaintext password.

### R-003 — Authenticated YASWEB HTML/iframe snapshots are enabled by default and have no evident retention policy
- **Severity:** P1
- **Evidence:** `apps/yasweb/src/yasweb/config.rs:276-281,304-306,329-335` defaults `save_html_diagnostics` to true. `apps/yasweb/src/main.rs:832-838` enables persistence unless explicitly disabled (or diagnostics mode is requested). `apps/yasweb/src/yasweb/browser/debug.rs:44-68` writes authenticated page and frame HTML; `persist_html` creates `debug_html` under the executable directory and writes snapshots (approximately lines 71-149 and 334-370).
- **Scenario:** A normal run using a new or legacy config stores full authenticated page and cross-origin iframe HTML, which may include patient/customer data and session material.
- **Impact:** Sensitive data accumulates locally outside the structured redaction pipeline. No bounded retention/cleanup mechanism was found in the reviewed YASWEB runtime path.
- **Recommended fix:** Default this option to false; make diagnostic capture explicit and time-bounded, document the data sensitivity, and provide cleanup/retention controls. Keep an explicit opt-in for troubleshooting.
- **Required tests:** Default/legacy config behavior, explicit opt-in, cleanup/retention behavior, and runtime test proving no HTML files are created when disabled.

### R-004 — YASWEB TRACE payload logging does not redact patient/business PII
- **Severity:** P1
- **Evidence:** `apps/yasweb/src/yasweb/diagnostics.rs:16-37` redacts credential-like keys but not names, email, phone, MRN/MRNO, medical-record IDs, or other patient identifiers. `apps/yasweb/src/yasweb/api.rs:350-370` writes a redacted request payload to TRACE using this helper; the request body formatter also uses the same limited redaction path. Repository logging defaults file output to TRACE (documented in `AGENTS.md`).
- **Scenario:** API payloads containing patient or customer identifiers in ordinary fields are written to routine YASWEB application logs even though credentials are hidden.
- **Impact:** Sensitive personal/business data disclosure in log files and diagnostic bundles.
- **Recommended fix:** Apply a shared, centrally tested PII redaction policy to every YASWEB diagnostic path, including nested JSON and free-text fields. Avoid duplicating divergent redaction implementations.
- **Required tests:** Nested MRN/MRNO, medical-record ID, DOB/birth-year, names, email/phone, free-text payloads, and credential redaction; assert actual persisted log content, not only helper output.
- **PR overlap:** PR #555 states that it adds patient-identifier/free-text redaction to shared HTTP and YASWEB diagnostics. Verify that its final implementation covers the direct TRACE events above before closing this finding.

### R-005 — Failed ZIP validation can leave staged executables that are applied on a later updater run
- **Severity:** P1
- **Evidence:** `apps/crm_updater/src/crm_updater/update.rs:53-65` extracts a draft ZIP directly into the persistent downloads directory. `extract_zip` writes every enclosed file there (approximately lines 159-190). Only after extraction does `select_replacements` reject unconfigured or duplicate files (approximately lines 193-240). The ZIP itself has a `FileCleanupGuard`, but extracted files do not have a staging-directory cleanup guard. If no new draft exists on the next run, lines 67-80 collect any already-present configured source binaries and feed them back into `select_replacements`.
- **Scenario:** A ZIP contains one or more configured executable names plus an extra unconfigured file (or duplicate entries). The first run rejects the package after extraction but leaves the configured executable(s) in downloads. A later run finds no draft and treats those leftovers as already-staged binaries, bypassing the original package-level rejection.
- **Impact:** A package rejected by validation can be applied on a subsequent run; stale/partial extracted content can also be mistaken for a fresh update.
- **Recommended fix:** Extract into a unique invocation-owned staging directory. Validate the entire archive, expected file set, sizes, and authenticity before promoting selected binaries to the updater's trusted staging area. Always clean the staging directory on every failure path. Never treat files left by a failed package as a trusted pre-staged update.
- **Required tests:** Behavioral tests for extra entries, duplicate entries, corrupt archive midway through extraction, failure after extraction, and a second invocation proving rejected binaries cannot be applied.

### R-006 — Outlook update draft is deleted before the update package is validated
- **Severity:** P1
- **Evidence:** `apps/crm_updater/src/crm_updater/scripts/scan_update_drafts.ps1:33-37` saves the matching attachment and immediately calls `$TargetItem.Delete()`. ZIP decryption, extraction, package mapping validation, and replacement preflight happen later in Rust/PowerShell.
- **Scenario:** The downloaded attachment is corrupt, has the wrong password, contains unexpected files, or fails validation after Outlook deletes the draft.
- **Impact:** The only source copy of the update may be lost before the updater knows it can use the package.
- **Recommended fix:** Do not consume/delete the draft during discovery. Retain it until package validation and safe staging succeed; preferably move it to a processed/archive folder only after a defined successful commit point.
- **Required tests:** Simulate invalid archive and replacement failure; verify the draft remains recoverable and is not silently consumed.

### R-007 — Update ZIP extraction has no explicit archive resource limits
- **Severity:** P2
- **Evidence:** `apps/crm_updater/src/crm_updater/update.rs:159-188` iterates all ZIP entries and copies each decompressed stream to disk with `std::io::copy`; there is no configured cap for entry count, per-entry uncompressed size, total expanded size, or compression ratio.
- **Scenario:** A malformed or hostile update draft contains excessive entries or highly compressed data.
- **Impact:** Disk exhaustion, long-running extraction, and resource exhaustion before package validation.
- **Recommended fix:** Enforce limits on entry count, per-file and total uncompressed bytes, reject unsupported entry types, and extract into a quota-bounded temporary staging directory.
- **Required tests:** Oversized entry, aggregate size overflow, too many entries, and cleanup after limit rejection.

### R-008 — PR format job has write permissions and persists checkout credentials
- **Severity:** P1
- **Evidence:** `.github/workflows/test.yml:124-135` gives the format job `contents: write` and checks out the PR head without disabling credential persistence. Lines 155-167 run formatting, commit, and push changes back to the PR branch.
- **Scenario:** PR-controlled workflow/build content executes in a job that has a write-capable token available in the checkout context; same-repository PRs can receive write permissions.
- **Impact:** An untrusted or compromised PR workflow can potentially exfiltrate a write token or modify repository content. Automatic mutation also makes the tested commit differ from the original PR event.
- **Recommended fix:** Make PR validation read-only, use `persist-credentials: false`, and make formatting a check-only step. Provide a separate explicit maintainer-invoked formatting action if auto-fix is still desired, with an approval gate and narrowly scoped permissions.
- **Required tests:** Workflow static validation and a PR run confirming no token write permission or branch mutation is required.

### R-009 — Shared HTTP diagnostics locks do not coordinate separate processes
- **Severity:** P2
- **Evidence:** `src/http_diagnostics.rs:10-12` defines process-local `std::sync::Mutex` locks. Schema read-modify-write occurs under `SCHEMA_LOCK` (approximately lines 61-74); append writes occur under `LOG_LOCK` (approximately lines 133-149). These locks do not synchronize separate CRM/Runner/Tasker/WxCC processes.
- **Scenario:** Two instances of the same application write the same API log or response-schema file concurrently.
- **Impact:** Interleaved JSONL records, lost schema variants, or corrupted schema JSON.
- **Recommended fix:** Use an OS-level file lock for cross-process serialization and atomic replacement for schema metadata.
- **PR overlap:** PR #555 states that it adds OS-level locking and atomic schema persistence. Verify its implementation and concurrent-process tests before treating this finding as resolved.

### R-010 — Webex OAuth exchange and refresh requests have no explicit timeout
- **Severity:** P2
- **Evidence:** `apps/wxcc_handler/src/wxcc/auth.rs` uses `reqwest::Client::new()` for both authorization-code exchange (approximately lines 378-400) and refresh-token exchange (approximately lines 433-455), without a request timeout.
- **Scenario:** DNS, network, TLS, or upstream service stalls during OAuth.
- **Impact:** The command can remain pending indefinitely rather than returning a bounded error.
- **Recommended fix:** Reuse a configured client with explicit connect and total request timeouts; bound response-body size as well.
- **Required tests:** Local mock server that stalls connection/body and proves timeout/error propagation.

### R-011 — Configured email-template read failure can continue with an empty email body
- **Severity:** P2
- **Evidence:** `apps/tasker/src/tasker/email/client.rs:461-470` converts a template read error into an empty string after logging the error. The flow continues to render and send the email (approximately lines 560-650).
- **Scenario:** Email sending is enabled and a configured template exists but is unreadable due to permissions, transient I/O, or corruption.
- **Impact:** Tasker can send an empty or malformed email while reporting the bucket as processed.
- **Recommended fix:** Propagate the read error or deliberately fall back to the known built-in default template; do not continue with an empty body.
- **Required tests:** Unreadable configured template with sending enabled must either fail before sending or use the documented fallback.

### R-012 — Updater rollback tests primarily inspect source text rather than runtime behavior
- **Severity:** P2
- **Evidence:** `apps/crm_updater/src/crm_updater/update.rs` tests such as `update_script_preflights_replacements_before_stopping_apps` and `update_script_stages_verifies_and_rolls_back_partial_replacements` inspect strings/order in `apply_update.ps1`; they do not execute the script against controlled processes/files and prove rollback state.
- **Scenario:** Script text contains the expected marker but runtime behavior differs due to PowerShell semantics, process locks, path resolution, or timing.
- **Impact:** CI can pass without proving the updater's critical replacement/rollback invariant.
- **Recommended fix:** Add Windows behavioral integration tests using temporary executable fixtures and controlled child processes; assert file hashes and original process run state after injected failures.
- **Required tests:** Partial replacement failure, restart failure, process-stop timeout, rollback failure reporting, and successful restart commit point.

## CI/CD and repository quality findings

### CI-001 — No stable aggregate PR gate
- **Severity:** P1 (for the stated every-PR merge requirement)
- **Evidence:** `.github/workflows/test.yml` has separate conditional jobs for detection, format, Clippy, tests, JS, PowerShell, and dependency audit, but no final job that aggregates all required outcomes.
- **Impact:** There is no single deterministic check name that can be configured as the required merge status for all PR types.

### CI-002 — PR workflow path filters skip some PRs entirely
- **Severity:** P1 relative to the user's request for every PR; otherwise P2
- **Evidence:** `.github/workflows/test.yml:8-28` uses a path allowlist that excludes Markdown-only changes and several repository configuration files. GitHub does not start this workflow when a PR changes only excluded paths.
- **Impact:** Those PRs receive no quality-gate run from this workflow.
- **Conflict requiring decision:** Root `AGENTS.md` contains an existing repository memory saying this workflow should trigger only for Rust files, `Cargo.toml`, and `Cargo.lock`. The user's current request asks for review before every PR is merged. Resolve this scope conflict before changing triggers.

### CI-003 — Format job mutates PR branches and later jobs check out a mutable branch name
- **Severity:** P2
- **Evidence:** Format job runs `cargo fmt` and pushes a new commit (lines 152-167); later Clippy/test jobs check out `pull_request.head.ref` (lines 186-191 and 221-225), not the immutable PR head SHA or synthetic merge commit.
- **Impact:** CI may test a different commit than the triggering PR event, and does not reliably validate the merge result against the current base branch.
- **Recommended fix:** Check out the event's merge commit for PR validation (or default PR checkout behavior), make formatting check-only, and ensure all jobs validate the same immutable commit.

### CI-004 — Dependency audit does not enforce configured license and ban policies
- **Severity:** P2
- **Evidence:** `.github/workflows/test.yml:294-320` runs `cargo audit` and `cargo deny check advisories` only. Root `deny.toml` contains `[licenses]` and `[bans]` policy, but those sections are not evaluated by this command.
- **Impact:** License allowlist and duplicate-version policy are not enforced in CI.
- **Recommended fix:** Run the complete configured `cargo deny check` (or explicit advisories/licenses/bans checks) and document any justified exceptions with rationale and review/expiry criteria.

### CI-005 — Cache sharing across independent matrix jobs is not equivalent to one sequential build cache
- **Severity:** P2
- **Evidence:** Clippy and test use separate Windows runners per package matrix while sharing the same `rust-repo-windows` cache key. Jobs restore independent cache snapshots and can race to save the same immutable cache key.
- **Impact:** Repeated compilation and nondeterministic cache contents reduce cache effectiveness; each package's clippy/test/build is not reusing one live target directory.
- **Recommended fix:** Prefer the requested single sequential Windows job: format check, language validation, affected-package Clippy, tests/builds, and dependency checks with one cache/target directory. Keep package detection deterministic and fail closed.

### CI-006 — Required branch-protection status settings could not be verified
- **Status:** Unknown, not a confirmed defect.
- **Evidence:** Rulesets endpoint returned an empty list; branch-protection endpoint returned 403 due the connected GitHub integration lacking administration permission.
- **Action:** After workflow implementation, a repository administrator must configure the final stable gate as a required status check and verify direct pushes are restricted. Do not claim branch protection is absent.


### R-013 — Update packages are not cryptographically authenticated
- **Severity:** P1 release blocker (also documented by the repository)
- **Evidence:** `apps/crm_updater/src/crm_updater/update.rs:62` decrypts ZIPs using the fixed embedded password `123456`; no signed manifest or trusted signature verification is performed before replacement. `md/PRODUCTION_READINESS.md` explicitly records that the updater has no trusted signature/independently authenticated digest and that the password does not authenticate the package.
- **Scenario:** A package is replaced or tampered with before the updater applies it; the embedded ZIP password is public in the source and is not an authenticity control.
- **Impact:** The updater cannot prove that executable files came from the trusted release pipeline.
- **Recommended fix:** Design a signed release manifest (or enforced Authenticode publisher verification) with a trust anchor embedded in the updater. Verify the signature and every binary digest before stopping applications or extracting into trusted staging. Do not treat a digest delivered inside the same untrusted ZIP as authenticity.
- **Required tests:** Reject modified manifest, modified executable, unknown signer, missing signature, expired/revoked key policy as applicable, and confirm no target process/file is touched before verification.
- **Disposition:** Keep as a release blocker until a trusted signing/verification design is implemented. Do not change the existing ZIP password as a substitute for signing.

### R-014 — Runner process-tree cleanup can synchronously block a Tokio worker during cancellation
- **Severity:** P2
- **Evidence:** `apps/runner/src/runner/engine/process.rs` implements `Drop` for `ProcessTreeGuard`; on Windows it invokes `std::process::Command::status()` for `taskkill /F /T` (approximately lines 169-194). The guard is armed after child spawn and disarmed only on the normal completion/explicit timeout path.
- **Scenario:** The async `run_process` future is cancelled/dropped while a child process is active; the guard's destructor synchronously waits for `taskkill` on the runtime thread.
- **Impact:** Cancellation cleanup can block a Tokio worker for the duration of the OS process-tree termination command. This is especially undesirable during shutdown or multiple simultaneous cancellations.
- **Recommended fix:** Keep the child kill-on-drop fallback, but move process-tree supervision/termination to a dedicated blocking worker or an explicit supervisor lifecycle that can await cleanup. Preserve the guarantee that descendants are terminated.
- **Required tests:** Abort a running task with a child/grandchild process and verify the tree is gone while unrelated Tokio tasks continue making progress.

## Additional CI hardening recommendations
- Pin third-party GitHub Actions to immutable full commit SHAs (with Dependabot updates) where practical; mutable major-version tags are a supply-chain hardening gap, not a confirmed compromise.
- Add workflow lint/security validation (for example actionlint and an Actions security scanner) to catch invalid expressions, unsafe permissions, untrusted expression interpolation, and dangerous triggers.
- Consider adding `#![forbid(unsafe_code)]` to each independent application crate root. The shared root crate already forbids unsafe code; this lint does not automatically apply to workspace member crates. No production unsafe block was confirmed in the targeted scan.

## Additional observations (not yet classified as defects)
- The workspace/package separation is explicit and generally appropriate for the six independent executables.
- Runner process execution has bounded stdout/stderr capture and timeout/process-tree cleanup paths; do not re-report old unbounded-output or unbounded-queue claims without fresh evidence.
- The local Runner GUI parser has explicit request/header/body bounds and rejects chunked transfer encoding; the old unbounded-request claim in historical audits is stale.
- CRM's shared token store uses Windows DPAPI, while WXCC and YASWEB configuration storage currently do not use the same protection.
- ZIP path traversal is partially mitigated by `ZipFile::enclosed_name()`; the remaining updater concern is staging/cleanup, authenticity, and archive resource limits.
- Many `unwrap`/ `expect` occurrences are in tests or guarded by immediately preceding invariants. Do not mechanically remove them without tracing reachability.
- The root crate has `#![forbid(unsafe_code)]`; each independent app crate should be checked for its own crate-level lint policy. No confirmed production unsafe block was established by the initial targeted search.
- Large files (Runner GUI templates/handlers, CRM GUI fetcher, YASWEB API, WxCC data) are maintenance hotspots, not automatic SRP defects. Refactor only where concrete coupling or change risk is demonstrated.

## Next audit work
1. Complete module-by-module review for Runner, CRM, Tasker, YASWEB, WxCC Handler, CRM Updater, and shared utilities.
2. Reconcile every historical audit finding against current source and mark fixed/stale/open with evidence.
3. Review JavaScript/PowerShell assets and test behavior, not only Rust.
4. Finalize severity and report only confirmed findings.
5. Resolve the PR trigger-scope conflict with the user.
6. Implement the approved PR quality gate and documentation on this branch; keep a single open PR and do not merge automatically.

### R-015 — Unreadable configured Tasker email template is silently converted to an empty email body
- **Classification:** Confirmed functional defect (not a security-risk claim).
- **Severity:** P2.
- **Evidence:** `apps/tasker/src/tasker/email/client.rs:461-470` calls `read_to_string` for an existing configured template, logs the I/O error, and substitutes an empty string. The normal rendering path then wraps that empty content as an HTML body and continues to `send_email_fn` (`client.rs`, approximately lines 560-650). The Outlook script assigns the supplied HTML file content to `$mail.HTMLBody` without rejecting an empty body (`apps/tasker/src/tasker/email/outlook_mail.ps1`, HTML body loading section).
- **Trigger:** A configured template path exists but becomes unreadable (for example, access denied, transient I/O failure, or a file-system error).
- **Impact:** Tasker can report successful email processing after sending or displaying a blank email, rather than failing before delivery or deliberately using the built-in default template.
- **Smallest safe correction:** Propagate the template read error with the path in context, or explicitly fall back to the built-in template. Do not silently replace a read failure with an empty body.
- **Regression test:** Use an existing but unreadable template fixture (or inject a template-reader function that returns an I/O error); assert the send callback is not invoked unless the documented fallback is used.


## PR Quality Gate implementation status on review branch

The following workflow changes have been committed on `audit/full-code-review-pr-quality-gate`:
- Removed `pull_request.paths` filtering; all PRs targeting `main` now trigger the workflow, including documentation-only PRs.
- Added the stable aggregate job name **PR Quality Gate**. It always evaluates required job results and fails on failure/cancellation; change-specific validation jobs may be skipped when the detector marks them inapplicable.
- Changed formatting to `cargo fmt --all` and `cargo fmt --all -- --check` so every workspace member is included.
- Changed dependency policy validation from `cargo deny check advisories` to `cargo deny check`, which evaluates the configured cargo-deny checks rather than advisories alone.

These changes are implemented but have **not yet been exercised by a GitHub Actions run**. They are not yet configured as a required merge status check. The branch-protection/ruleset setting remains an administrator action.


### R-016 — Malformed Facebook Forms PATCH bodies can trigger unintended CRM mutations
- **Classification:** Confirmed functional defect.
- **Severity:** P2.
- **Evidence:** `apps/runner/src/runner/gui/routes.rs` parses PATCH bodies with `serde_json::from_str(...).unwrap_or_default()`. For `/api/crm/facebook/forms/{id}/toggle-enabled`, a malformed or empty body becomes JSON null; missing/invalid `is_enabled` is then converted to `false` with `unwrap_or(false)`. The route forwards that value to `crm-facebook-form-toggle`. `apps/crm/src/main.rs` requires a boolean and calls `toggle_crm_facebook_form`; `apps/crm/src/crm/gui_fetcher.rs:1607-1628` sends the resulting `is_enabled` value to the CRM PATCH endpoint. Therefore malformed input can actively disable a form.
- **Related path:** For `/api/crm/facebook/forms/{id}/branch`, a malformed body becomes null, then missing `branch_id` becomes JSON null. `apps/crm/src/crm/gui_fetcher.rs:1630-1654` sends that null as the branch update, which can clear the existing branch assignment.
- **Trigger:** A client sends an empty, malformed, or structurally invalid JSON body to either PATCH endpoint.
- **Impact:** A request that should be rejected can instead disable a Facebook form or clear its branch assignment.
- **Smallest safe correction:** Reject invalid JSON with HTTP 400. For toggle, require an explicit boolean `is_enabled`. For branch assignment, distinguish an explicitly supplied `null` (if clearing is supported) from a missing property, and validate the type before dispatch.
- **Regression tests:** Invalid JSON and missing/wrong-type `is_enabled` must return 400 and never invoke the backend operation; missing `branch_id` must be rejected, while explicit `null` may clear only if that is the documented API contract.


### R-017 — CRM Open Sohail converts malformed PowerShell output into an empty report and continues to email
- **Classification:** Confirmed functional defect.
- **Severity:** P2.
- **Evidence:** `apps/tasker/src/tasker/crm_open_sohail/powershell.rs` parses the PowerShell-generated JSON into `Vec<ExtractedSlicerDataset>`; on deserialization failure it logs the error and returns `Vec::new()` instead of propagating the error. `apps/tasker/src/tasker/crm_open_sohail/mod.rs` then passes that empty vector to `process_extracted_data`, generates the HTML report, and proceeds to `reply_all_email` unless the test-only HTML setting is enabled. `reports.rs` generates an empty report body when there are no datasets.
- **Trigger:** PowerShell exits successfully but writes malformed/truncated JSON (for example, partial output, an unexpected schema, or a file-write interruption).
- **Impact:** The task can send a blank CRM Open Sohail report instead of failing and preserving the previous/expected report.
- **Smallest safe correction:** Propagate JSON deserialization errors with the output path and a bounded diagnostic excerpt. Decide explicitly whether a valid empty array is acceptable; if not, reject it before email generation.
- **Regression test:** Extract JSON parsing into a pure helper and assert malformed/truncated JSON returns an error; assert the caller does not invoke the email sender on parse failure. Keep a separate test for the documented valid-empty-data behavior.


### R-018 — CRM Manager and WxCC OAuth HTTP clients have no explicit request deadline
- **Classification:** Reliability improvement; not classified as a security risk or a confirmed functional defect.
- **Severity:** Informational / P3 improvement.
- **Evidence:** CRM Manager constructs clients with `reqwest::Client::builder()` in `apps/crm/src/main.rs` without setting `timeout` or `connect_timeout`. WxCC OAuth code exchange and refresh use `reqwest::Client::new()` in `apps/wxcc_handler/src/wxcc/auth.rs`. The main WxCC data `ApiClient` is already configured with a 60-second timeout in `apps/wxcc_handler/src/wxcc/data.rs:105-123` and is explicitly excluded from this observation. Reqwest 0.13.4 documents the default total request timeout as “no timeout”.
- **Operational effect:** A stalled DNS/connect/read/response path can leave an API operation pending until the caller or process is otherwise interrupted. Yasweb already configures a client timeout; the CRM downloader also sets a per-request timeout, so this is not a repository-wide absence.
- **Recommendation:** Define service-appropriate connect and total request deadlines for CRM Manager and the two WxCC OAuth requests. Keep the existing 60-second WxCC data-client timeout. Test timeout propagation using a local server that never completes a response.
- **Status:** Optional reliability improvement; do not block merge solely on this item without an agreed timeout policy.


### R-019 — Working-hours editor inserts stored profile values into HTML without context escaping
- **Classification:** Confirmed HTML output-encoding defect.
- **Severity:** P2 (local Runner GUI; exploitability depends on who can supply/import Runner configuration).
- **Evidence:** `apps/runner/src/runner/gui/handlers.rs:645-674` accepts the profile ID and day start/end strings from the form without validating their character set or time format, and `profile_commands.rs` persists them without additional validation. In `apps/runner/src/runner/gui/templates.rs`, `render_wh_edit_page` builds `action_url` from the stored profile ID and inserts it directly into a single-quoted HTML `action` attribute. It also inserts stored `start` and `end` strings directly into single-quoted `value` attributes in `days_html`. These values are not escaped at the HTML-attribute sink.
- **Impact:** A profile imported from a crafted config, or created through a crafted form submission, can break out of the attribute context and inject markup/script into the local Runner GUI when the profile is edited.
- **Smallest safe correction:** Validate profile IDs as a constrained path-safe identifier; validate time values as `HH:MM`; HTML-escape every dynamic attribute value, including `action_url`, `start`, and `end`. URL-encode IDs when constructing route paths.
- **Regression tests:** Render a profile containing quotes, ampersands, angle brackets, and invalid time strings; assert the output remains a single form/action and no injected attributes/elements are created. Assert invalid IDs/times are rejected at the handler/dispatcher boundary.

### R-020 — Working-hours update ignores the route ID and trusts the posted hidden ID
- **Classification:** Confirmed functional/API correctness defect.
- **Severity:** P2.
- **Evidence:** `apps/runner/src/runner/gui/routes.rs:370-374` extracts the target profile ID from `/working-hours/update/{id}` and passes it to `handle_wh_update`. The handler signature names that argument `_id` and ignores it; instead, it reads `id` from the request body and constructs the profile to update. `profile_commands.rs` then selects the profile to replace using that body-supplied ID.
- **Impact:** A request addressed to one profile can overwrite a different profile if the posted `id` differs from the route ID. A stale or modified form can therefore update the wrong profile.
- **Smallest safe correction:** Use the route ID as the authoritative update target. Reject a body ID that differs, or remove the ID field from the update body entirely.
- **Regression test:** POST to `/working-hours/update/A` with body `id=B`; assert the request is rejected and profile B remains unchanged.

