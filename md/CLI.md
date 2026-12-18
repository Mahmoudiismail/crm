# CLI Reference

This document describes the command-line options declared by the current binary entry points. Run an executable with --help for the parser help for the exact build. Help and version display requests are successful CLI outcomes (exit code 0); malformed arguments remain errors with a non-zero exit code.

## Runner

```powershell
runner.exe [--config <PATH>]
```

- --config PATH selects Runner's JSON configuration. Relative paths are resolved from the executable directory; absolute paths are used unchanged.
- --manifest is a hidden integration option that prints Runner's AppManifest and exits.

## CRM

```powershell
crm.exe [--report <REPORTS>] [--config <PATH>] [--start-date <DATE>] [--end-date <DATE>] [--custom-download-folder <PATH>] [--ticket-status <NAMES>] [--lead-status <NAMES>]
```

- --report REPORTS accepts comma-separated report names and defaults to tickets.
- --config PATH selects the CRM configuration file.
- --start-date DATE and --end-date DATE override configured date boundaries. Flexible formats and dynamic expressions are described in [Fetcher](./FETCHER.md).
- --custom-download-folder PATH overrides the download folder for this run; it does not persist the override.
- --ticket-status NAMES selects comma-separated active Ticket status names in GUI mode. Runner exposes this multi-select only when Tickets are selected.
- --lead-status NAMES selects comma-separated active Lead status names in GUI mode. Runner exposes this multi-select only when Leads are selected.
- --branch VALUE selects active CRM branch names, codes, or IDs in GUI mode. Runner exposes this as a multi-select with Select All and Clear All actions and serializes new selections as a JSON string array (e.g. `["North","East, Main"]`). A legacy single branch value or comma-separated list remains supported; omitting it or clearing all selections preserves the all-branches behavior.
- In direct GUI-mode CLI use, omitting a status argument fetches all active statuses for that report.
- --manifest is a hidden integration option; in GUI mode it loads live status options using the registered CRM config.

## Yasweb

```powershell
yasweb.exe --name <REPORT[,REPORT...]> [OPTIONS]
```

- --name selects one or more configured report names.
- --type selects the report type when applicable.
- --config selects the config file; default is yasweb_config.json.
- The top-level `Api` config field selects direct MIS API execution when `true`; `false` or an omitted field keeps the existing browser/iframe engine.
- --filters supplies filter values in the configured CLI format.
- --start-date and --end-date supply date boundaries mapped through each report's start_date_key and end_date_key. Missing date-key mappings mean the corresponding date filter is skipped.
- --download-path overrides the output directory.
- --add-time-to-file adds a time suffix to output filenames.
- --monthly is a hidden compatibility option.
- --manifest is a hidden integration option.

## Tasker

```powershell
tasker.exe [--config <PATH>] [--task <INDEX>] [--only-call-center] [--send-exceptions] [--start-date <DATE>]
```

- --config PATH selects tasker_config.json. Relative paths are resolved from the executable directory.
- A legacy positional config path is still accepted and is interpreted relative to the current working directory.
- --task INDEX runs one configured task using a 1-based index.
- --only-call-center runs the Call Center-specific email path for the selected task and skips standard team/branch email generation.
- --send-exceptions selects the configured exception-ticket reporting path.
- --start-date DATE overrides the Sat Figures start date and is valid only with --task 6.
- --manifest is a hidden integration option.

Tasker executes configured tasks in order and returns a non-zero result when a configured task fails. See [Tasker](./TASKER.md).

## CRM Updater

```powershell
crm_updater.exe [--config <PATH>] [--update-only] [--logs-only]
```

- --config PATH selects updater_config.json. Relative paths are resolved from the executable directory.
- --update-only runs only the update pipeline.
- --logs-only runs only local report/log collection.
- With neither selector, collection runs before the update pipeline.
- --manifest prints the AppManifest and exits.

## AppManifest

Runner-compatible applications expose a hidden --manifest option. It prints the argument schema as JSON and exits successfully. See [Manifest Schema](./MANIFEST_SCHEMA.md).


## WXCC Handler

```powershell
wxcc_handler.exe [--config PATH] config init
wxcc_handler.exe [--config PATH] config check
wxcc_handler.exe [--config PATH] auth login
wxcc_handler.exe [--config PATH] auth refresh
wxcc_handler.exe [--config PATH] auth status
wxcc_handler.exe [--config PATH] data collect [--output PATH]
```

- `config init` creates `wxcc_config.json` when missing; `config check` validates settings.
- `auth login` opens the default browser, receives the registered localhost callback, validates OAuth state, exchanges the code, and saves tokens.
- `auth refresh` refreshes the stored access token; `auth status` reports authorization state without exposing token values.
- `data collect` collects Webex Contact Center configuration data and exports CSV.
- Manual `auth authorize-url` and `auth exchange-code` commands are not exposed.
- Runner provides a dedicated Login button for a registered `wxcc_handler.exe`; scheduled Runner tasks continue to use the manifest's non-interactive `data-collect` action.


## WXCC Handler backend process mode

The hidden `--process-request` switch accepts one versioned JSON request on stdin and emits one structured response on stdout. It preserves the existing `--manifest`, `--action`, and subcommand interfaces.

Current allowlisted operations:

- `wxcc-inventory`: reads WxCC Contact Center sites, teams, skill profiles, agent/desktop profiles, multimedia profiles, users, and queues. Requires the existing Contact Center read scope.
- `webex-org-users-list`: reads all organization identities through Webex SCIM 2.0. Requires `identity:people_read` or `identity:people_rw` and suitable organization administrator permissions.
- `webex-licenses-list`: reads the organization license catalog through `GET /v1/licenses`. Requires `spark-admin:licenses_read` and the appropriate administrator role.
- `webex-locations-list`: reads `GET /v1/locations`; requires `spark-admin:locations_read`.
- `webex-workspaces-list`: reads `GET /v1/workspaces`; requires `spark-admin:workspaces_read`.
- `webex-places-list`: reads `GET /v1/places`; requires `spark-admin:places_read`.
- `webex-user-create`: creates an organization identity through SCIM 2.0 after checking for an existing username. Requires `identity:people_rw`.
- `webex-user-update`: partially updates SCIM first name, last name, display name, and title. Requires `identity:people_rw`.
- `webex-user-status`: activates/deactivates a SCIM organization identity through the `active` attribute. Requires `identity:people_rw`.
- `webex-user-licenses-assign`: assigns one or more existing license IDs to an existing user through `PATCH /v1/licenses/users`. Requires `spark-admin:people_write` and `spark-admin:licenses_read`; HTTP 206 is returned as partial success.
- `wxcc-user-get`: retrieves the complete WxCC user resource by ID.
- `wxcc-user-update`: reads and then PUTs the complete WxCC user resource with selected site/team/skill profile/desktop profile/multimedia profile and capability changes. Requires `cjp:config_write` (or `cjp:config`).

The two inventories are intentionally separate. No CRM or Webex credentials are passed in process arguments.


The SCIM identity operations accept operation-specific JSON object payloads through stdin and never accept credentials in the payload. A create retry checks the remote username first because SCIM create does not provide an idempotency key. SCIM create alone does not assign licenses or provision a WxCC agent; the separate license assignment and WxCC user update operations implement those subsequent steps.


Webex license assignment uses `PATCH /v1/licenses/users` with `spark-admin:people_write`; the license catalog uses `GET /v1/licenses` with `spark-admin:licenses_read`. The process operation validates selected license IDs and returns HTTP 206 as partial success. Because the patch response may show previous license state, callers must read back the user before marking assignment verified.

The Runner routes `GET /api/wxcc/users/{id}`, `POST /api/wxcc/users/update`, and `POST /api/webex/users/licenses` call these process operations. The license assignment result includes `verification_required`; after assignment, refresh Webex/WxCC inventory and inspect the user before treating provisioning as complete.
