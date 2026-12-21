# Architecture

## Repository and package structure

The repository is a Cargo workspace. Each executable package owns its implementation under `apps/<name>/src/`. The root `crm_tool` library provides shared manifest contracts, utilities, and managed PowerShell script infrastructure.

| Binary | Main source | Responsibility |
|---|---|---|
| runner | apps/runner/src/main.rs, apps/runner/src/runner/** | Scheduling, local GUI, task admission, pipelines and child-process lifecycle |
| crm | apps/crm/src/main.rs, apps/crm/src/crm/** | CRM authentication, API requests and report downloads |
| yasweb | apps/yasweb/src/main.rs, apps/yasweb/src/yasweb/** | Headless browser report automation |
| tasker | apps/tasker/src/main.rs, apps/tasker/src/tasker/** | CSV/report processing, Excel automation and Outlook workflows |
| crm_updater | apps/crm_updater/src/main.rs, apps/crm_updater/src/crm_updater/** | Local diagnostics collection and application update orchestration |
| wxcc_handler | apps/wxcc_handler/src/main.rs, apps/wxcc_handler/src/wxcc/** | Official-API Webex Contact Center operations |

Shared manifest and utility contracts plus the generic managed-script engine are exported through `src/lib.rs`. Tasker and CRM Updater keep their PowerShell template catalogs inside their own app packages.

## Runtime responsibilities

### Runner

Runner is the process-plugin host. Its package-local build script preserves the compile-time `BUILD_TIME` value after the implementation was moved out of the root crate. It loads `registered_apps` from runner_config.json, starts the scheduler and local HTTP GUI, and on Windows provides a system-tray interface. It launches each registered executable as a separate OS process, supervises its output/timeout, and retains support for arbitrary external EXEs and shell commands. A separate backend-process transport is being added for first-party JSON stdin/stdout requests; it does not change task execution semantics. First-party process plugins expose a versioned `AppManifest`; legacy external applications without a plugin API version remain supported.

Runner tasks can contain multiple steps and actions. Sequential steps execute actions in order; parallel steps execute actions concurrently. Post-run steps are a separate pipeline executed after the main pipeline succeeds. Application-level locks and the execution manager coordinate admission and prevent duplicate task execution while the same task is queued or running.

### CRM

CRM is a one-shot CLI worker. It authenticates against the configured CRM service, requests selected report types, downloads report payloads, and writes exports into the configured download directory. Its hidden `--process-request` mode owns the `crm-users-list`, `crm-tickets-list`, `crm-leads-list`, and `crm-calls-report` operations. Ticket and Lead listing reuse the authenticated GUI JSON endpoints, active status dropdown, configured date bounds, pagination, deduplication, and follow-up ordering. Calls reuses the existing signed-URL report download pipeline and returns generated CSV filenames to Runner. The `crm-users-list` operation reuses Cognito authentication, paginated `users` and `task/ticket/agent-profile` reads, and the existing user/profile merge logic. In GUI mode, its live process manifest obtains active Ticket/Lead status options from the CRM dropdown endpoint so Runner can expose status multi-selects; only selected status IDs are fetched. Ticket exports can be split into bounded date ranges and fetched concurrently; see [Fetcher](./FETCHER.md) and [Downloader](./DOWNLOADER.md).

### Yasweb

Yasweb supports two selectable report engines configured by the top-level `Api` field in yasweb_config.json. `Api: false` (the backward-compatible default) retains the existing headless Chrome/iframe automation; `Api: true` executes the MIS report workflow through the authentication and MIS APIs and generates XLSX files locally from returned report rows and column metadata, without launching Chrome. Both engines share report definitions, filters, date-key mappings, output naming/path rules, and the configured concurrency limit. Runner owns recurring scheduling and date-period expansion; Yasweb receives dates for each invocation and does not independently split a Runner period into monthly batches. The API and browser engines are independent and failures do not trigger automatic cross-engine fallback.

### Tasker

Tasker is a configured worker that processes tasks from tasker_config.json. Its task implementations include CSV analysis, dashboard refresh, CRM Open Sohail, department splitting, OPD analysis, SAT figures and users export. It uses shared CSV utilities and, where configured, Windows Excel/Outlook COM automation through managed PowerShell scripts.

For csv_analysis, ticket output and lead output are distinct artifacts. The ticket result remains at output_file; when recent lead exports exist, lead_result.csv is written beside it. For GUI exports, a populated Team column is authoritative and legacy assignment mapping is applied only to rows with blank Team; non-GUI processing remains unchanged. Only eligible Call Center leads are included in the Call Center leads attachment. Other teams remain in the durable lead result for review. See [Tasker](./TASKER.md).

### WXCC Handler

WXCC Handler is a Windows-only command-line process plugin. It uses official Webex OAuth and Webex Contact Center APIs, stores its OAuth client settings and token pair in wxcc_config.json for V1, and does not use browser automation. Its operational commands and feature status are documented in [WXCC Handler](./WXCC_HANDLER.md).

### CRM Updater

CRM Updater supports two operational paths: collecting local logs/reports into timestamped folders and applying staged executable replacements. The replacement script runs detached so the updater process can exit before its own executable is replaced. The updater's package trust limitation is documented in [CRM Updater](./CRM_UPDATER.md) and [Production Readiness](./PRODUCTION_READINESS.md).

## Configuration and persistence

Each executable has a dedicated configuration file. Defaults are generally located beside the executable; CLI overrides and legacy path behavior are documented in [Configuration](./CONFIG.md) and [CLI](./CLI.md). Configuration writes use shared atomic-write/merge helpers where integrated. Runner mutations are serialized with in-process config access and read back after persistence to detect failed saves.

## Manifest contract

The AppManifest describes an application's name, description and accepted CLI arguments. First-party CRM, Tasker, Yasweb, CRM Updater, and WXCC Handler workers declare `plugin_api_version: 1`; Runner is the host process. When `registered_apps[].plugin_api_version` is configured, Runner rejects missing or incompatible manifest versions before launch. When the registry field is absent, Runner skips the compatibility probe and preserves legacy external-app behavior. Argument metadata supports data types, required flags, defaults, options, dependencies and autofill. Runner uses the manifest both to construct app forms and to avoid passing unsupported date arguments. See [Manifest Schema](./MANIFEST_SCHEMA.md).

## Logging and process management

Applications use the shared tracing setup with configured stdout/file levels. Runner maintains a top-level scheduler log and per-task execution logs. Its task logger can recover after its log file is moved or deleted and writes a redacted configuration snapshot when the log is reopened. Task-specific logs contain bounded child-process stdout/stderr and non-zero exit diagnostics. CRM Manager additionally writes request and Webex/WxCC backend-operation diagnostics to the dedicated `logs/crm_manager.log` file, carrying the same build/session identity without recording request bodies or credentials. Runner starts Unix child actions in a dedicated process group; timeout and cancellation terminate the process group on Unix and use `taskkill /T` on Windows before reaping the direct child.

Managed PowerShell templates are maintained as source files and embedded at build time where wired through include_str!. ScriptManager persists managed scripts under the executable directory and passes runtime values as separate arguments/data files rather than interpolating them into script source.

## Security boundaries

- Runner's control GUI is intended for loopback access; non-loopback binding is rejected by startup validation.
- State-changing GUI operations require POST rather than GET.
- CSV parsing is strict by default; code paths requiring different parsing behavior must opt in explicitly and document the reason.
- Runtime secrets and configuration values must not be written to logs without redaction.
- CRM Updater's legacy ZIP password and archive hash checks do not authenticate the publisher; see its production gate.

## Independent build and deployment

See [Build and Release](./BUILD.md) for package-specific CI selection, local build commands, and Windows release verification.

Each executable package can be built independently with `cargo build --release -p <package>`. The release workflow accepts one package, a comma-separated selection, or all, while preserving executable filenames in the ZIP. Updating Tasker does not require rebuilding or replacing runner.exe; the two remain separate processes. CRM Updater applies only configured executables present in an update ZIP, leaving omitted applications untouched. The shared crm_tool library is rebuilt only as a dependency of the selected package.

## Backend process request/response protocol

The shared `crm_tool::process_contract` module defines the version-1 JSON envelope used by explicit backend process operations. Requests are supplied over stdin and responses are emitted as one JSON document on stdout; diagnostics belong on stderr or application log files. The shared types enforce protocol version, request ID, operation identifier, object payload, bounded request size, response correlation, and mutually exclusive success/error response shapes. Runner's dedicated backend transport writes requests to stdin, drains stdout/stderr concurrently with independent caps, enforces a timeout, validates the response envelope, and can pass a registered app's config path through a separate `--config` argument.

CRM exposes the read-only `crm-users-list` operation through its hidden process mode. Runner exposes that inventory through `GET /api/crm/users`, locating the CRM executable and config from `registered_apps`. CRM credentials remain inside CRM; Runner only coordinates the process and returns the structured result. WXCC Handler exposes separate SCIM, Admin Licenses, and Contact Center inventory/user-update operations through the same process contract. Existing CRM report CLI and manifest behavior remain unchanged.


### CRM Manager backend process integrations

- Runner invokes CRM and WXCC Handler through the versioned stdin/stdout process contract. It does not own either system's credentials or API clients.
- CRM currently exposes the read-only `crm-users-list` operation through `crm.exe --process-request`.
- WXCC Handler exposes `wxcc-inventory` for Contact Center sites, teams, skill profiles, desktop/agent profiles, multimedia profiles, users, and queues; `webex-org-users-list` for the separate organization-wide SCIM directory; `webex-licenses-list` for license catalog reads; SCIM create/update/status operations; Webex license assignment; and WxCC user detail/assignment updates.
- SCIM reads use the already-granted `identity:people_read` or `identity:people_rw` scope; SCIM create/update/status writes require `identity:people_rw`. No extra `Identity:SCIM` scope is required.
- Runner routes: `GET /api/crm/users`, `GET /api/wxcc/inventory`, `GET /api/wxcc/users/{id}`, `POST /api/wxcc/users/update`, `GET /api/webex/users`, `GET /api/webex/licenses`, `GET /api/webex/locations`, `GET /api/webex/workspaces`, `GET /api/webex/places`, and Webex user create/update/status/license POST routes. All resolve the registered owning executable and its config path.
- Webex license catalog reads use `GET /v1/licenses` and require `spark-admin:licenses_read` plus the appropriate organization administrator permission.
- Webex SCIM identity create/update/activate/deactivate use the currently granted `identity:people_rw` scope. Webex license assignment uses `spark-admin:people_write` plus `spark-admin:licenses_read`. WxCC site/team/skill/agent/multimedia profile and Contact Center capability updates use `cjp:config_write`. CRM user mutations remain unavailable because no supported CRM user write contract has been established; CRM Manager exposes CRM inventory as read-only.


Webex Admin catalog reads for Locations, Workspaces and Places use `spark-admin:locations_read`, `spark-admin:workspaces_read` and `spark-admin:places_read`. The deprecated Workspace Locations endpoint is not used. `spark:kms` is present in the configured grant but is not needed by the current user-management workflows.

Alpine.js 3.17.6 is vendored locally under `apps/runner/src/runner/assets/js/alpine.min.js` with its MIT license notice. The shared Runner shell, dashboard status watcher, CRM Manager, task schedule editor, step/action controls, dynamic manifest inputs, application preview handlers, and task form submit/preview bindings use Alpine directives and component state. JavaScript assets contain no direct DOM `addEventListener` bindings; dynamic form controls attach Alpine directives before insertion and are initialized by Alpine's mutation observer. No Alpine CDN runtime is used.

## Log build and process identity

Every first-party workspace executable embeds a validated full Git commit SHA, UTC build timestamp, Cargo profile, target triple, and a worktree-dirty indicator. The shared `crm_tool::utils` metadata provider supplies a process ID and a stable per-process session ID. Application log files begin each new session with a delimited metadata header; ordinary tracing lines also include the application name, full commit SHA, and session ID. The commit SHA is the authoritative code identity; Cargo package versions are not used to distinguish log builds.

Runner's independent task logger writes the same metadata header to each task log and records task identity separately. When it launches a first-party process plugin, Runner records the target executable path and probes `--build-info` to record the child's embedded commit without substituting Runner's own commit. Child executables independently emit their own metadata. Managed scripts are identified as scripts hosted by their parent executable, not as independently compiled binaries. Historical logs remain readable and are not rewritten.

## CRM Manager identity and inventory mapping

- CRM Manager keeps Webex SCIM organization identities separate from WxCC Contact Center resources at the API boundary. The UI joins them by normalized email for display, while SCIM user IDs remain the target for identity lifecycle actions and WxCC user IDs remain the target for Contact Center assignment actions.
- Webex identity `active` state is authoritative for identity enabled/disabled display. WxCC Contact Center enabled state is a separate capability and must not overwrite the Webex identity state.
- CRM user inventory entries are `{ user, agent_profile }` wrappers. User name/email are read from `user`; branch/team memberships are read from the associated `agent_profile.user` relationship data.
- CRM user mutations are proxied through the CRM process using the existing stable V6 contract: POST `/medi-crm/vault/v1/users`, PUT `/medi-crm/vault/v1/users/{id}`, and POST `/medi-crm/vault/v1/task/ticket/agent-profile/{id}`. Browser code must not call these source endpoints directly.
