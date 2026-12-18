Yasweb Application (Downloads): Custom download paths are supported and evaluated in priority order: CLI argument (`--download-path`), per-report config (`ReportConfig.download_path`), global config (`YaswebConfig.download_path`), falling back to a local `downloads` directory relative to the executable. Missing directories are created automatically using `std::fs::create_dir_all`.

Yasweb Automation (Browser Waits & Loaders): When injecting JavaScript blocks (such as clicking the search button or exporting reports), the scripts must dynamically utilize `timeout_minutes` from `YaswebConfig` inside polling wait loops instead of hardcoded iterative timeouts. The polling loops dynamically wait up to `timeoutMinutes * 60 * 1000` via loops with `await sleep(...)` breaking instantly upon condition satisfaction. Furthermore, `#loader_svg` must be evaluated alongside `.loading-screen-wrapper, mat-progress-bar, .dx-loadpanel` to handle all possible loader variants on legacy UI elements in Step 09.

Yasweb Automation (Step Logging): JavaScript evaluations are refactored into distinct micro-steps (e.g., "Step 6 (Wait & Export)") mapping fine-grained step executions and logging back to the Rust host. This guarantees high observability inside browser interaction workflows.

## Yasweb Process Cleanup
* To prevent headless browser instances from persisting as zombie processes in the background (especially on Windows) when tasks timeout or fail, the `browser` process `Arc<Browser>` is explicitly dropped (`drop(browser);`) immediately after `run_browser_tab()` finishes execution in `apps/yasweb/src/main.rs`. This relies on `headless_chrome`'s internal Drop implementation which issues process termination commands (e.g. `.kill()`).
Yasweb Automation (Error Handling): JavaScript micro-step evaluations must return a valid JSON string with an explicit `status` of `SUCCESS` or `ERROR`. Invalid JSON, a missing/invalid status, and unsupported status values must return a Rust `Err`; `ERROR` must also return `Err` through `evaluate_automation_step` so browser logic cannot silently continue on a broken DOM state.


## Browser failure diagnostics

Yasweb writes its normal application log according to `log_stdout_level` and
`log_file_level` in `yasweb_config.json`. During browser automation, look for
the `YASWEB RUN`, `YASWEB STAGE`, and `AUTOMATION STEP` entries. Each stage
records its start/end, result, elapsed milliseconds, and the error chain when it
fails.

For production privacy, authenticated page HTML and iframe DOM snapshots are persisted locally by default (`save_html_diagnostics: true`). Set `save_html_diagnostics: false` in `yasweb_config.json` to disable persistence. The file log level is TRACE by default, but TRACE does not control HTML persistence. Each browser-step snapshot attempts to capture the top-level document and the current document frames through CDP. Snapshot files are written through unique temporary paths and atomically renamed; frame URLs in logs have query strings and fragments redacted. Frame-capture failures are logged with the redacted frame URL and reason. Diagnostic HTML artifacts can contain credentials, session data, and customer information; set `save_html_diagnostics` to false during routine production runs and sanitize artifacts before sharing them. The option is independent of the log levels.

The diagnostic option is enabled by default. Set `save_html_diagnostics` to `false` when HTML snapshots are not required.

During `Step 4 (Fill Filters)`, TRACE logs include the visible filter-field inventory before and after filling (label, control type, current value, placeholder, accessible label, form-control name, and element ID). The inventory is included even when one or more requested filters fail. An explicitly supplied empty filter value clears only a matching `input[type="text"]`; other control types, including OwlDateTime controls, are left unchanged. OwlDateTime values are inserted through Chrome CDP native text input and must be accepted by the Angular control before Search can run. A filter omitted from the request remains unspecified.

For Standard Reports, date formats are enforced as `DD-MMM-YYYY 00:00` for the start boundary and `DD-MMM-YYYY 23:59` for the end boundary (for example, `08-Nov-2026 00:00` and `08-Nov-2026 23:59`). Report Manager date formatting and behavior remain unchanged.

Set `keep_open` to `true` in `yasweb_config.json` when you need the visible
browser to remain open for up to 60 seconds after a failure. This keeps the
browser available for manual inspection without writing page contents to disk.

A failed menu lookup, MIS click, MIS Reports transition, report-type selection,
report search, filter application, or download wait must return an error rather
than being treated as a successful run with an empty filter list.


## Concurrent report tabs

Each report execution uses its own Chrome process and a unique user-data profile directory; the configured shared semaphore caps simultaneous browser operations (default 6, zero means unlimited). Profile names include report, date, process ID, and a per-invocation run ID. Tab creation is serialized and retried up to three times when Chrome fails to deliver the target-created event. This prevents concurrent report jobs from navigating or modifying the same first tab. Regression tests cover distinct profile paths and semaphore limits. A live Yasweb run is still required to confirm behavior against the deployed Angular application.

## Filesystem safety and async responsiveness

Yasweb sanitizes report-name and date-derived filename components before creating temporary download folders, Chrome profile folders, or final report filenames. Path separators, control characters, and Windows-invalid filename characters are replaced, and traversal sequences are neutralized. The temporary download directory is created with checked async filesystem I/O; final report moves/copies run in `spawn_blocking` so large files do not block Tokio's async executor.

When concurrent reports discover new filter names, their configuration updates are serialized within the Yasweb process. Each update reloads and validates the current JSON while holding the update lock, adds only missing filters, and writes atomically. If the config cannot be read or parsed, Yasweb logs a warning and preserves the existing file rather than replacing it with a stale in-memory copy. This lock coordinates report tasks in one Yasweb process; it is not a cross-process file lock.


## MIS SPA navigation and report-frame readiness

Clicking the MIS module starts an Angular client-side route transition; it does
not guarantee that the parent tab URL changes synchronously. The browser flow
must wait up to 30 seconds for `/home/mis-report/module/` before inspecting the
frame tree. Do not re-click MIS while this route wait is still active. Only
after the route is reached should the automation discover the current iframe,
create a fresh CDP execution context, and run the report-frame readiness check.
If the route does not appear within the initial bounded wait, attempt the
existing MIS navigation recovery once, then return a diagnostic error with the
last observed URL if the route is still absent. Once the route is reached,
iframe readiness waits
for the configured deadline without refreshing the parent tab; this avoids
restarting a healthy but slow iframe and prevents unnecessary beforeunload prompts.
See `md/yasweb-spa-race-condition.md` for the failure history and regression coverage.


## Runner filter argument compatibility

Runner builds external-app command lines from the arguments declared by the
Yasweb manifest. The manifest exposes dynamic `--filter-<key>` arguments so
Runner can render report-specific controls and cached dropdown options. The
Yasweb CLI accepts these dynamic flags at its process boundary and converts
them into the existing `--filters <JSON>` representation before Clap parsing.
The legacy `--filters` JSON argument remains supported and is merged with
dynamic flags; an explicitly supplied dynamic flag takes precedence for the
same key.

Filter option caches are aggregated across reports by filter key. Reports
without cached options do not erase options already known for another report.
The Runner form evaluates `depends_on` against every selected `--name`
checkbox, and optional dropdowns start with an empty selection. Do not add
report titles or placeholder labels to a filter's option list: options must be
actual values accepted by the corresponding MIS filter. If the live report
does not expose its option values in the available DOM snapshot, discover them
from the rendered filter control during a live run before editing the config.


## Report download recovery

If report navigation or a later SPA readiness step returns an error after export has started, Yasweb performs a short bounded recovery wait. The run is treated as recovered only when the current run creates or changes a spreadsheet file and that file remains stable with no temporary download in progress. Existing unchanged reports never satisfy recovery; when no new completed file appears, the original navigation/export error is returned.


## MIS report result readiness before export

After Search, automation waits for the rendered DevExtreme report grid to
contain rows or expose an explicit empty-results message. A transient zero-row
grid is not a completed report. Grid state, busy indicators, loaders, and the
enabled Export control must remain consistent for three consecutive polling
samples before export; state is checked again immediately before the click.
Timeout diagnostics include report name, visible row count, explicit-empty
state, grid busy state, loader state, and Export availability.

This DOM-readiness safeguard does not guarantee semantic completeness of
server-side report data. Validate the exported workbook against the source
report when investigating missing records. A live Yasweb run is required to
confirm the deployed report's exact empty-state markup.

Report-frame execution contexts are resolved again for every automation step.
The resolver reads all current parent-page iframe sources and matches them to
the current Chrome frame tree. It must not reuse a stale iframe reference or
select an arbitrary cross-origin child when several frames exist. If multiple
frames are present and none matches, the step fails with iframe-source and
frame-URL diagnostics; a single child frame may be used as a bounded fallback.

Completed spreadsheet downloads are also opened and structurally checked before
Yasweb reports success: XLSX/XLS workbooks must expose a readable worksheet,
and CSV exports must parse as records. This detects truncated or corrupt files;
it does not establish that every server-side matching record was exported.


## Direct MIS API execution mode

Yasweb has two independent execution engines selected by the top-level `Api` field in `yasweb_config.json`:

- `"Api": false` or an omitted field selects the existing Chrome/iframe engine. This is the compatibility default.
- `"Api": true` selects the direct MIS API engine. The API path branches before temporary browser profiles or Chrome processes are created.
- There is no automatic fallback. An API failure remains an API failure so the selected transport is observable.

The API client derives the service host from the configured portal URL and uses the authentication service on port 8036 and MIS service on port 8078 in the captured deployment. It reads `TENANT_ID` from `configuration/app-settings.config.json` and sends it as `x-tenant-id`. Login uses the configured employee ID and password, loads the employee's sites, requires exactly one `isDefaultSite`, and signs in to that site. The web client's encrypted SignIn request format is reproduced; signed ES256 responses are verified against the portal's published P-256 public key when signature headers are present. Passwords and tokens must never be written to logs or persisted by the API client.

The captured MIS report request flow is:

1. `GetMISReportList` using report mode 1 for Standard Report or 3 for Report Manager; report names must resolve to exactly one entry.
2. `GetAssociatedMisReportList`; select the unique default associated report, or the only result when exactly one exists.
3. `GetSearchFilters`; map configured values to API filter metadata and reject missing mandatory parameters or unknown configured filter names.
4. `GetreportColumns`; preserve server display order and visibility.
5. `GetReportData`; reject API validation failures and empty result sets.

The historical HAR captured MIS requests with `x-tenant-id` and no Cookie or Authorization header. A later production run (2026-11-30) showed the deployed MIS endpoint rejecting requests with `The access token provided is empty or not valid`. The API client therefore retains `tokenData.accessToken` in memory and sends it as `Authorization: Bearer <accessToken>` on MIS requests; the authentication bootstrap calls (`LoginMode`, `Sites/ByUser`, and `SignIn`) do not receive this bearer header. This is a deployment-contract update based on the newer runtime error and must still be validated against the live service. On HTTP 401/403, one serialized re-login replaces the shared session token and the original request is retried exactly once with the latest token. If another report has already refreshed the session, the request reuses that token instead of logging in again. Tokens must never be logged or persisted.

API mode creates XLSX or CSV files locally from `reportData` and `reportColumns`; it does not depend on the API's `excelFile` field or the browser's export button. XLSX output splits across worksheets when needed (default maximum 1,000,000 data rows per sheet), repeats the MIS metadata/header/footer layout on each sheet, preserves `MIS_Report` as the first worksheet, and keeps Tasker's row-6 header contract. CSV output is buffered and streamed through the CSV writer with correct escaping and a UTF-8 BOM. Both formats include visible columns in API display order and preserve string identifiers such as values with leading zeros. The `export` settings apply only to API mode; Browser mode downloads the server-generated workbook unchanged and performs no local conversion or post-download splitting. Output path precedence, filename collision handling, optional time suffixes, and filter-cache persistence remain shared with browser mode. The configured `timeout_minutes` bounds API HTTP requests as well as the existing browser waits.

For API-mode diagnostics, inspect the endpoint name, HTTP/API status, report name, row count, and column count. Maximum-level TRACE diagnostics now record request and response payloads after credential redaction; report rows can contain sensitive or patient information and must remain local. A missing or ambiguous default site, report, or associated report is a configuration/metadata error and is not silently guessed.

## Maximum-detail diagnostics (TRACE)

Yasweb diagnostic capture is intentionally more detailed than ordinary application logging. The file log defaults to `TRACE`. The hidden `--diagnostics` flag forces both file and console levels to `TRACE` and enables browser HTML snapshots for one run without changing `yasweb_config.json`; the PowerShell runner passes this flag automatically.

### What is captured

- **Direct API mode:** each HTTP request has a correlation ID, timestamp, method, URL, request headers, request body, elapsed time, HTTP status, response headers, response body, and transport/read errors. The app-settings and response-signature public-key requests are also recorded.
- **API validation/workflow:** API envelope status checks, validation failures, report selection, configured/discovered filter counts, authentication refresh decisions, retries, and endpoint errors are recorded as structured TRACE/WARN events.
- **Browser mode:** Chrome DevTools Protocol Network is explicitly enabled with large request/response buffers. Logs include request metadata and headers, available POST data, response metadata and headers, response bodies when CDP makes them available, loading failures, WebSocket handshakes/frames, EventSource messages, console entries, and JavaScript exceptions. CDP response-body retrieval failures are logged as unavailable rather than silently omitted.
- **HTML diagnostics:** existing page and iframe snapshots remain controlled by `save_html_diagnostics`; the diagnostic runner temporarily enables them for the capture run.

The logs are detailed application logs, **not a Rust-generated HAR file**. Browser-only CDP fields that the Rust wrapper does not expose are not fabricated.

### Credential and data handling

Credential-like JSON fields (passwords, tokens, authorization values, cookies, secrets, and session IDs) and sensitive HTTP header values are redacted before logging. The encrypted SignIn wire body is omitted; its structured payload is logged only after credential redaction. Binary bodies are represented by their byte count. Non-JSON browser POST, WebSocket, and EventSource payloads are omitted with their character count because the recorder cannot safely identify embedded credentials in arbitrary form/binary payloads.

Redaction does not identify every possible patient or business-data field. Request/response bodies and HTML snapshots may therefore contain patient information, employee identifiers, filters, or report rows. Store diagnostic output on a trusted local machine, restrict access, inspect it before sharing, and never commit diagnostic bundles to Git. The PowerShell runner does not upload data anywhere.

### PowerShell runner

Source: `apps/yasweb/src/yasweb/scripts/Yasweb-Diagnostics.ps1`  
Installed beside the executable as `scripts/yasweb/Yasweb-Diagnostics.ps1` through `ScriptManager`.

Run a report with maximum diagnostics (the script passes the hidden `--diagnostics` flag to force TRACE logging and HTML snapshots, runs Yasweb with the original configuration, extracts only the new log segment, collects newly written HTML snapshots, writes a summary, and creates a ZIP):

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\yasweb\Yasweb-Diagnostics.ps1 `
  -Action Run `
  -ExecutablePath "C:\CRM\yasweb.exe" `
  -ConfigPath "C:\CRM\yasweb_config.json" `
  -Arguments @("--name", "OPD- Average Patients seen No of Schedule", "--type", "Report Manager")
```

The output is written under `scripts/yasweb/diagnostics/<run-id>/`, with `yasweb.log`, `console.log`, `run.json`, `summary.txt`, optional `debug_html/`, and a sibling ZIP archive.

Analyze the newest run:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\yasweb\Yasweb-Diagnostics.ps1 -Action Analyze
```

Rebuild the summary and ZIP for a specific run:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\apps\yasweb\scripts\Yasweb-Diagnostics.ps1 -Action Collect -RunDirectory ".\scripts\yasweb\diagnostics\<run-id>"
```

The script is embedded with `include_str!` and installed through `ScriptManager`; manual edits to the installed copy are preserved while the embedded source remains unchanged. The runner does not create or rewrite a temporary configuration file; Yasweb uses the original config path and retains its normal runtime persistence behavior.

## Unified per-report filter settings

Each report keeps its current filter values in `filters`, its cached dropdown choices in
`filter_options`, and validation/fallback policy in `filter_settings`. Each
`filter_settings` entry is keyed by the filter name and supports:

```json
"filter_settings": {
  "Hospital": {
    "Mandatory": true,
    "Default": "Dr. Soliman Fakeeh Hospital- Jeddah"
  },
  "Region": {
    "Mandatory": false,
    "Default": null
  }
}
```

`Mandatory` is a nullable boolean during migration: `true` and `false` are
explicit settings, while `null` preserves API metadata behavior and is treated
as optional by the Browser-side preflight. Configured mandatory checks run
before API authentication or Chrome startup; when API metadata supplies an
inherited mandatory flag, Yasweb validates it before requesting report columns
or report data. Legacy report
date keys are migrated as explicitly mandatory to preserve the previous
start/end-date requirement. Set `Mandatory` to `false` to override an API
metadata mandatory flag. `Default` is optional; a non-empty runtime/CLI
value takes precedence, followed by the saved current filter value, then the
non-empty Default. Mandatory validation runs for every selected report before
API authentication or browser startup. A mandatory filter with no resolved
value stops the report before data retrieval, with the report and filter name
in the error.

On first startup after this change, Yasweb adds missing filter settings to
existing report filters and date keys, then atomically persists the migration.
Existing filter values, date formats, report settings, and cached dropdown
options are retained. Newly discovered filters receive default settings.

API and Browser modes use the same value resolution and mandatory validation.
Both modes continue to discover and persist dropdown options under the
corresponding report's own `filter_options` map; options are not shared between
reports in the config. API mode ignores config-only filters with empty values
when the MIS metadata does not expose them, but a non-empty unmapped value is
reported as an error rather than silently discarded.


## API XLSX layout compatibility

API-generated `MIS_Report` workbooks use the same worksheet row layout as the Browser export:
- Worksheet row 1 remains blank so the populated range starts at row 2.
- Rows 2–4 contain the selected site name, report name, and resolved `FROM_DATE`/`TO_DATE` values; row 5 is blank.
- Row 6 contains the headers, and report data starts on row 7. A blank separator and export timestamp/employee-ID footer follow the data.
- The worksheet uses the `MIS_Report` name, merged metadata/footer rows, wrapped headers/data, column sizing, and a freeze pane at `A7`.

The API column sequence follows the MIS `GetreportColumns` metadata: visible columns are sorted by the server-provided `displayOrder` (ascending), with missing order values placed last. This is the server-defined Browser display order; Yasweb must not replace it with alphabetical, response-object, or locally invented ordering. Hidden columns remain excluded. If the server provides an `SLNO` column, it stays at its original position; a synthetic `S#` column is added only when report rows contain serial values but the visible server metadata does not include that column.

The header offset is intentional: Tasker's OPD extraction reads `range.rows().nth(4)`, which resolves to worksheet row 6 because the leading blank row is outside the populated range. Keep this layout stable unless Tasker's extraction is changed and tested in the same PR. API and Browser data can still differ when the reports are executed at different times; matching workbook layout does not imply snapshot-equivalent report data.

### Invocation temporary-download cleanup

Each Yasweb report invocation creates a uniquely named `yasweb_downloads_tmp_*` directory that includes its unique run ID. An invocation-scoped cleanup guard removes only that directory when the report succeeds, fails, or is cancelled. Successful finalization may remove it earlier after moving all report files; the guard treats that already-removed directory as a normal no-op. It must never sweep shared temporary directories or another concurrent invocation's downloads. Chrome profiles, logs, diagnostics, and configured persistent output directories are outside this cleanup scope.

## Log build provenance

Each Yasweb process writes a session metadata header to `yasweb.log`, including the full embedded Git commit and a unique process session ID. Trace lines repeat the app, commit, and session identity. The standalone `Yasweb-Diagnostics.ps1` console capture begins with the target executable's probed build metadata and a separate diagnostics-script session ID; the copied `yasweb.log` segment retains the Rust application's own session header. This distinguishes the diagnostic host script from the Yasweb executable.
