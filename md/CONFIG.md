# Configuration Guide

All applications manage their own specific configuration files but work in tandem with the central `runner`. By default, configurations are placed in the same directory as the executable.

## `runner_config.json`

This file controls the GUI, global timing, task scheduling, and process-plugin registry. The `registered_apps` array is the explicit registry for managed first-party workers and arbitrary external executables. Each entry retains its existing `id`, executable path, config path, and concurrency policy; no migration is required. The optional `plugin_api_version` field opts an entry into strict process-plugin compatibility checks. When an application is registered or updated through the Runner GUI, Runner probes its `--manifest` and stores the advertised version automatically; legacy executables that do not expose a versioned manifest remain unchanged. For manually maintained configuration files, the field can still be set explicitly.

```json
{
  "gui_host": "127.0.0.1", // strictly validated. Must be loopback (127.0.0.1 or localhost)
  "gui_port": 8787,
  "poll_interval_seconds": 30,
  "allow_shell_tasks": false,
  "log_retention_days": 30,
  "registered_apps": [
    {
      "id": "my_crm",
      "name": "Local CRM Tool",
      "executable_path": "crm.exe",
      "config_path": "config.json",
      "plugin_api_version": 1
    }
  ],
  "tasks": [
    {
      "id": "fetch_all",
      "name": "Daily Fetch",
      "enabled": true,
      "kind": {
        "type": "external_app",
        "app_id": "my_crm",
        "args": {
            "--report": "all"
        }
      }
    }
  ]
}
```

## CRM Fetch Range Behavior

When `gui=false`, legacy ticket exports are automatically split into requests covering at most three calendar months each, with up to three initial ranges processed concurrently. When `gui=true`, the GUI API path sends the configured date range to each Ticket status request and paginates the JSON response; it does not use the legacy three-month signed-URL batching.

## Application Configurations

Executables spawned via Runner or run manually have their own configurations. Each worker reads its own configuration; Runner's runner_config.json is a separate orchestration configuration.

- **`runner_config.json` (Runner):** Override the default file with `runner.exe --config <PATH>`. Relative paths are resolved from the executable directory.
- **`updater_config.json` (CRM Updater):** Override the default file with `crm_updater.exe --config <PATH>`. Relative paths are resolved from the executable directory.
- **`tasker_config.json` (Tasker):** Override with `tasker.exe --config <PATH>`. Relative paths supplied with this flag are resolved from the executable directory. The legacy positional config path remains supported and is resolved from the current working directory.
- **`yasweb_config.json` (Yasweb):** Selected with `--config <PATH>`; the CLI default is `yasweb_config.json`.

- **`config.json` (CRM):** Cognito user pool, API endpoints, credentials. Override the default with `crm.exe --config <PATH>`; relative paths are resolved from the executable directory and absolute paths are used unchanged. Can override the standard `Downloads` folder using `custom_download_folder`. The CLI argument `--custom-download-folder` overrides this config key for a single run without persisting to `config.json`. Includes CRM-specific download configuration properties:
  - `gui`: (Default: `false`) Uses the CRM Manager JSON API pagination flow for Tickets, Leads, and Users. When enabled, Runner loads active Ticket and Lead status options from `master/task-drop-down`; users select the statuses to fetch in the Runner form. The selected statuses are fetched across all branches. Direct CLI invocations without status selections fetch all active statuses. Calls and incomplete reservations retain the existing fetcher.
  - `ticket_page_size`: (Default: `1000`) Number of Ticket records requested per GUI API page when `gui=true`. Offset starts at `0` and advances automatically by the number of records returned; do not configure offset manually.
  - `recent_download_window_seconds`: (Default: 30) Recent completed-report suppression window in seconds. Set to `0` to always fetch. For date-ranged tickets, calls, and leads, suppression requires a completion marker for the same requested range and all files recorded by that marker to still exist; a lone recent chunk file is not proof of completion. In legacy mode, Users are fetched as one direct Base64 payload. In GUI mode, Users and Agent Profiles are paginated JSON requests and the recent-file check applies to the GUI export. This is not a general CRM execution cooldown.
  - `remember_secrets`: (Default: `false`) Controls where CRM secrets are persisted. With `false` (default), passwords and tokens are omitted from the JSON config; token cache is protected separately with Windows DPAPI and passwords are never cached. With `true`, the password and tokens are stored in JSON for compatibility.
  - `retention_days`: (Optional) If configured with a value greater than `0`, the CRM process will clean up older downloaded CRM reports (`ticket_report_*`, `call_logs_*`, `lead_report_*`, `users_*`) modified longer than `retention_days` days ago. Missing, `null` or `0` disables cleanup. Unrelated files in the directory are safely preserved.

  ```json
  {
    "username": "my_user",
    "gui": true,
    "ticket_page_size": 500,
    "recent_download_window_seconds": 60,
    "retention_days": 14
  }
  ```
- **`yasweb_config.json`:** Dual browser/API report execution configuration, cached filter mappings, report timeout limits, and API-only export settings. The top-level `Api` boolean selects the engine: `false` (default, including when the field is absent) keeps the existing Chrome/iframe workflow; `true` uses the direct MIS API and creates XLSX or CSV files locally from API report data. The API engine does not launch Chrome and does not automatically fall back to browser mode. The same `concurrency`, report definitions, filters, date-key mappings, download-path precedence, and CLI arguments are shared by both engines. API mode requires the existing username/password and a unique default site for the employee. Example: `{ "Api": true }`. The `timeout_minutes` field controls browser report-frame readiness, filter dropdown readiness, report generation (Step 6 loader), and XLSX download in browser mode; in API mode it bounds HTTP requests. The parent MIS SPA route has a separate 30-second wait and at most one bounded navigation retry; iframe readiness does not refresh the page. `concurrency` defaults to 6 simultaneous report operations across the selected engine; `0` means unlimited. `save_html_diagnostics` defaults to `true` in browser mode and persists authenticated page/iframe HTML; it has no effect in API mode. Set it to `false` to disable browser snapshots. It is independent of TRACE log verbosity because snapshots may contain session and customer data. `start_date_key` and `end_date_key` are dictionaries containing `key` and `format` fields to specify both the web UI filter name and its exact expected date/time format (e.g. `{"key": "FromDate", "format": "%d-%m-%Y 00:00"}`). When a report's date format is empty, Yasweb defaults Standard Report start/end keys to `%d-%b-%Y 00:00` and `%d-%b-%Y 23:59` respectively (for example, `08-Nov-2026 00:00` and `08-Nov-2026 23:59`), while Report Manager keeps `%d-%b-%Y`; other report types retain the existing date/time defaults. Standard Report always enforces these two boundaries even if older custom formats are present; explicit formats remain preserved for Report Manager and other report types. Report filter values explicitly submitted as empty strings are persisted as empty values rather than treated as missing updates; during Fill Filters, an explicitly empty value clears only a matching `input[type="text"]`; other control types are left unchanged. API export configuration is nested under `export` and applies only when `Api: true`: `format` accepts `xlsx` (default) or `csv`; XLSX worksheet splitting defaults to enabled with `max_rows_per_sheet: 1000000`. Every XLSX worksheet repeats the existing MIS metadata/header/footer layout, keeps `MIS_Report` as the first sheet, and preserves Tasker's row-6 header contract. CSV is written incrementally with a UTF-8 BOM and standard CSV escaping. Browser mode remains unchanged: it downloads the server-generated workbook and ignores the API export settings. Example: `{ "Api": true, "export": { "format": "xlsx", "xlsx": { "split_worksheets": true, "max_rows_per_sheet": 1000000 } } }`.
- **`tasker_config.json`:** Tasker tasks like CSV pivoting, team mappings, Outlook configuration, and leads reporting for the Call Center. Includes `send_exceptions` to dynamically read from `category_exceptions` and skip standard team branch logic for exception tickets.

### Registered app config precedence

For a registered external application, `registered_apps[].config_path` is the default configuration path. If the task action supplies a non-empty `--config <PATH>` argument, that action-level value takes precedence. If the action-level value is absent or blank, Runner passes the registered app's `config_path`. Runner's own `--config <PATH>` is separate: it selects the Runner configuration used by startup validation, the scheduler and the GUI.

### Merging and Persistence Behavior
- Across all configurations, missing properties in files are systematically injected with application defaults using a recursive object merge via `utils::merge_json`.
- Arrays are normally treated as *atomic*: an existing array is preserved as-is, and defaults are applied only when the field is absent. The `tasks` field is a deliberate exception for configuration auto-healing: task objects are recursively merged, and Tasker tasks that have a `type` are matched by that type rather than list position so reordering tasks does not mix settings between task types. New opt-in task defaults with `enabled: false` are appended only when that task type is not already configured. An empty `tasks` array is populated from defaults.
- File saves leverage `atomic_write`, which writes and syncs a temporary file beside the destination before replacing it; a bare relative filename uses the current working directory. This prevents partially written JSON from an interrupted write, and malformed existing JSON is reported rather than replaced with defaults. Optional unconfigured strings and arrays are suppressed natively from the JSON output.
- Runner mutations are serialized with GUI/API reads through a shared in-process lock. After each mutation, Runner reloads `runner_config.json` and verifies that the saved JSON matches the intended in-memory configuration; task edits also verify the editable task fields after normalization. Read-back failures are surfaced to the caller instead of returning a successful save response.

*(See respective markdown files for detailed schemas of these components).*

### `CrmOpenSohailConfig`

Specific to the `crm_open_sohail` task. Inherits all fields from `DashboardUpdaterConfig` at the root object level, and introduces specific settings for generating enriched emails based on Excel slicers.

| Field | Type | Description |
|---|---|---|
| `team_mapping_file` | String | Path to the CSV mapping Team Names to Receiver Names (Owners) and emails. |
| `body_template_file` | Option<String> | Custom HTML template for the email body. |
| `subject_template` | Option<String> | The subject of the dispatched email. |
| `branch_filter` | Option<Vec<String>> | Filter applied to Slicers to restrict the parsed branches. |
| `month_filter` | Option<Vec<String>> | Filter applied to Slicers to restrict parsed months. |
| `fallback_oul` | Option<String> | Value mapped in the OUL column when a team is missing from the mapping file. |


## Security Model

- **Loopback Enforcement**: Runner GUI binds to `127.0.0.1` (localhost loopback). Binding to non-loopback `gui_host` addresses (such as `0.0.0.0` or local network interfaces) without protection is rejected on startup to prevent unauthenticated remote control.
- **HTTP GET Safety**: State-changing operations (`/create`, `/update/...`, `/delete/...`, `/run/...`, `/enable/...`, `/disable/...`, `/run-all`, `/working-hours/create`, `/apps/create`, etc.) strictly require `POST` requests. `GET` requests to state-changing endpoints are rejected with `HTTP 405 Method Not Allowed`.

### Process plugin compatibility

CRM, Tasker, and Yasweb are first-party process plugins. Their `--manifest` JSON includes `plugin_api_version: 1`. When a registered app sets `plugin_api_version` (currently `1` for first-party workers), Runner requires the executable to return a valid `--manifest` with the matching version before launch. If the field is absent, Runner does not probe the executable and preserves legacy external-app behavior. Existing configs therefore remain compatible; add `plugin_api_version: 1` to managed first-party worker entries to enable enforcement. The registry remains explicit in `runner_config.json`; placing an executable on disk does not silently register or execute it.


- **wxcc_config.json (WXCC Handler):** Webex Integration credentials, OAuth scopes, locally stored access/refresh tokens, token expiry, pending OAuth state, and log levels. Tokens and client secret are stored in local JSON for V1; DPAPI is not used. The file is created beside wxcc_handler.exe and can be selected with `wxcc_handler.exe --config PATH`. Do not commit a populated config file. See [WXCC Handler](./WXCC_HANDLER.md).
