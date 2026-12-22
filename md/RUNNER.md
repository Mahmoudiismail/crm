# Runner Application GUI

## CLI Configuration

Runner accepts `--config <PATH>` to select its configuration file instead of the default `runner_config.json`. Relative paths are resolved from the executable directory; absolute paths are used unchanged. The selected file is used consistently by startup validation, scheduling, and the GUI.

Runner writes a redacted configuration snapshot into `runner.log` at startup. If `runner.log` is moved or deleted while Runner is running, the next log event recreates it and writes the snapshot again. Sensitive values whose keys indicate passwords, tokens, secrets, credentials, authorization, or API keys are redacted.

CRM Manager has a separate append-only diagnostic log at `logs/crm_manager.log` beside the Runner executable. It records CRM Manager page/API requests with UTC timestamps, HTTP status, duration, outcome and safe error codes. Webex/WxCC backend operations additionally record operation start/completion/failure, elapsed time, executable name and returned item counts when available. The log begins with the shared build/session metadata header (full build commit, profile, target, session ID, process ID and UTC start time). It is created automatically on first CRM Manager activity. Request bodies, authorization headers, tokens, passwords and user records are not written to this log. `runner.log` remains the general Runner and scheduler log.


The Runner GUI provides an interface to configure tasks, applications, and pipelines. It is accessible via HTTP according to `gui_host` and `gui_port` inside the selected Runner configuration file (default `runner_config.json`).

## Application Config Selection

A registered application's `config_path` is its default configuration path. An action-level `--config <PATH>` argument overrides that default for that action. If the action argument is blank or omitted, Runner passes the registered app's configured path.

## Multiple Steps and Execution Modes
Tasks inside the Runner support executing multiple sequential or parallel actions within "Steps". You can configure an unlimited number of Steps and Actions inside the GUI by clicking **Add step** or **Add action**.

A single step has an execution mode:
- **Sequential**: Every action executes in order. The pipeline halts if an action fails.
- **Parallel**: Every action executes at the same time concurrently. The pipeline halts if any action fails.

Tasks can also configure **Post Run Steps**, which trigger their own isolated step pipeline if and only if the main step pipeline completes successfully.

## Application Concurrency & Lock Management
Step-level application locking is managed by `AppLockManager`:
- Non-concurrent applications (`allow_concurrent_tasks = false`) acquire an exclusive semaphore for the step duration.
- Multiple non-concurrent applications required within a step are sorted deterministically and acquired in order to prevent deadlocks.
- Semaphores are held for the step duration and automatically released on step completion, error, or cancellation.
- Tasks waiting for an application lock remain in `running_task_ids` with `waiting_for_app` status reported in the GUI.
- **Duplicate Task Prevention**: The Execution Manager is the authoritative admission point. It serializes queue commands and rejects a task ID that is already queued or running, preventing overlapping executions even when concurrent callers read the same earlier status snapshot. The regression test verifies the actual number of task process executions, not only a transient queue/status snapshot. On Windows, the race test passes its PowerShell script using `-EncodedCommand` so the shell argument parser cannot strip the script's quoting.


## Runner V1 Regression Verification

Focused regression coverage protects three runtime guarantees:
- Concurrent requests for the same task ID result in one execution while that task is queued or running.
- A `TaskLogger` initialization failure remains retryable; after the filesystem failure is removed, a later log call initializes the logger and writes its message.
- An existing malformed `runner_config.json` causes the Runner process to exit unsuccessfully without replacing the file with defaults.
- Manifest arguments with unsatisfied `depends_on` conditions are excluded from the saved action argument map; Node's built-in test runner covers hidden, available, and period-mapped arguments.

## Task Dispatch Feedback and Config Persistence

- Manual **Run Task** and **Run All** requests wait for the Execution Manager to confirm queue admission. A closed scheduler/queue channel, missing task, already queued/running task, or queue-send failure must be shown as an error rather than a successful trigger message.
- The execution manager remains the final duplicate-admission authority; status snapshots are not a guarantee that a concurrent request has not already queued the same task.
- Runner GUI and task API reads use the shared configuration lock also used by mutations, so a page does not read the file midway through a configuration update.
- Every mutation through the dispatcher reloads the selected Runner configuration file after its atomic save and compares the persisted configuration with the expected configuration. A read-back mismatch is returned as an error.
- Task edits additionally compare the saved editable task fields with the normalized submitted task. Runtime-managed fields (`last_run_at`, `last_status`, and `next_run_at`) are excluded because they can change independently of the edit form.
- The runner's top-level log reports scheduler dispatch; detailed execution outcomes remain in each task's task-specific log.

## HTTP GUI Security Constraints
The Runner enforces strict application and network layer protections to secure its control plane:
- **Host Validation**: Binding to a non-loopback host interface (`0.0.0.0` or external IP) in `gui_host` without protection is actively rejected at startup, keeping access limited to local configurations (`127.0.0.1`, `localhost`).
- **Connection Timings**: Connections are subject to a strict `10`-second absolute parsing deadline via `tokio::time::timeout` to avoid unauthenticated connection hangs.
- **Memory & Parsing Limits**: The HTTP logic enforces maximum header parsing bounds (`64KB`) and strictly rejects request payloads exceeding `2MB` (`MAX_BODY_BYTES`) via exact `Content-Length` checks, rejecting fragmented or chunked uploads to prevent overflow.

## Scheduling Engine & Manual Execution
Tasks define their execution pattern through one or multiple schedules (Interval, Daily, Weekly, Monthly, Once). The scheduling engine (`generate_upcoming_executions_for_app`) actively evaluates constraints like working hours and week-offs before dispatching.

- **Manual Execution**: If a task is configured without any schedules (`schedules: []`), it represents a purely Manual execution mode. The task remains logically "enabled" in the configuration but will never be executed automatically by the background scheduling loop. It relies solely on manual triggers from the GUI or System Tray interface.

## External Application Date Periodization Modes
Periodization and dates (`period_mode`, `start_date`, `end_date`) belong exclusively to `ExternalAppSpec`. `RunnerTask` does not own task-level periodization fields.

When an external application runs with a period, Runner passes date arguments only when their names are explicitly configured in the action's `start_date_arg`/`end_date_arg` mappings or discovered from the application's manifest. It does not inject generic `--start-date` or `--end-date` flags when the target application does not declare them. The `{start_date}` and `{end_date}` placeholders in explicitly configured argument values continue to be substituted. Before launch, Runner also removes any preconfigured argument whose manifest `depends_on` conditions are not satisfied by that action's effective arguments. This prevents stale or empty conditional flags (for example Tasker's `--start-date` when `--task` is not `6`) from leaking into the process command line, even when they remain in an older saved task configuration. Legacy applications without a manifest keep their existing argument behavior.

Each External Application action configures its own periodization mode alongside Start Date and End Date inputs. Daily periods use the existing application concurrency setting: enabled applications run their daily periods concurrently; otherwise Runner executes those periods sequentially.
- **Normal / Custom**: Standard single date range without period transformation (`[Start, End]`). Invalid/inverted date ranges (`start_date > end_date`) produce explicit errors.
- **Daily**: Generates one execution period per calendar day, inclusive of Start Date and End Date. Each period passes the same date as both its start and end.
- **Monthly**: Normalizes date range to complete calendar months from 1st of Start month to last day of End month.
- **Quarterly**: Normalizes date range to complete calendar quarters (Q1: Jan-Mar, Q2: Apr-Jun, Q3: Jul-Sep, Q4: Oct-Dec).
- **A Month**: Repeats the month determined by Start Date for each year between Start Year and End Year.
- **A Quarter**: Repeats the quarter determined by Start Date for each year between Start Year and End Year.

### Date Input Visibility
The GUI dynamically inspects the returned application `AppManifest` when a task action is created or an app is selected.
If the manifest does not explicitly declare date/periodization arguments (e.g. `start_date`, `end_date`, `period_mode`, or generic `date_var` arguments), the Periodization Mode and Date inputs are completely hidden from the user interface to prevent confusion, preserving layout relevancy to the specific tool executed. Manifest arguments hidden because their `depends_on` conditions are not met are also excluded when the action's arguments are serialized and saved; hiding the parent field container must not leave an empty or stale argument in `runner_config.json`. Mapped date arguments are likewise omitted from the ordinary argument map because Runner supplies their resolved period values at execution time.

### Fixed Date vs Dynamic Expression UI
For each External Application independently, Start Date and End Date support explicit selection between:
- **Fixed Date**: Specific calendar dates (e.g. `2026-01-01`).
- **Dynamic Expression**: Relative dynamic expressions (`today`, `yesterday`, `tomorrow`, `beginning_of_month`, `eomonth`, `next week`, and `next <weekday>`). For End Date, `next week` means six days after the resolved Start Date (a seven-day inclusive range). Example: Start Date `2026-11-06` resolves End Date to `2026-11-12`.

### Start-Before-End Resolution Semantics
Date expressions are evaluated sequentially:
1. Start Date is resolved first relative to current time.
2. End Date is then resolved using the resolved Start Date as its contextual base date. The special End Date expression `next week` resolves to Start Date + 6 calendar days, inclusive.
3. For relative weekday expressions (e.g. `next sat` for both Start and End), date resolution evaluates both to the exact same upcoming occurrence rather than advancing the End Date to the subsequent week.

## Explicit CLI Date-Range Validation

Before launching an external application, Runner validates a directly configured ISO date pair when both `--start-date` and `--end-date` are present. If the start date is later than the end date, Runner reports the invalid range and does not launch the child process. It does not silently swap dates. Non-ISO values and other argument names remain the target application's responsibility.

## Live Execution Preview

Execution schedules determine when an app runs independently of the report's Start Date and End Date. Preview generation evaluates future schedule times against a bounded five-year horizon from the last generated period, even when that period's explicit end date is in the past; the period dates remain the report range passed to the app.


External Application sections feature a robust **Preview** button displaying a visual calendar of upcoming periodic invocations directly within the GUI.
The preview is strictly bounded to the upcoming 10 evaluations (preventing unbounded computational recursion for tightly-scheduled tasks).

The frontend relies **100%** on the Rust backend API (`/api/tasks/preview`) as the authoritative source of truth. The backend API uses the exact same `generate_upcoming_executions_for_app` scheduling engine that evaluates live background tasks, meaning the GUI prediction is functionally identical to the background behavior, accurately rendering working hours blockages, week-off eliminations, and interval compounding.


## Tasker Task-Specific Arguments

Tasker's `--start-date` argument is declared as a manifest date input and depends on `--task=6` (Sat Figures). Runner must render that input only while Task 6 is selected and must omit it from invocations of every other Tasker task. This behavior is driven by the child application's manifest; Runner must not hardcode Tasker task indexes.

## External App Manifest Filters

Runner renders external-app arguments from the executable's manifest. For a
manifest argument declared as `list`, the UI must render a dropdown with an
explicit empty option so an optional filter is not silently applied by the
browser selecting the first item. Dependencies whose parent is a `multi_list`
must match any selected comma-separated value (for example, `tickets,leads`
satisfies both Ticket and Lead status dependencies). Scalar parent arguments
continue to use exact matching.

Yasweb declares report-specific filter arguments with `depends_on: { "--name":
[report names] }`. Cached options for a shared filter are merged across reports
rather than discarded when another report has no cached option list. At runtime
Runner passes the declared `--filter-<key>` values as separate process
arguments; Yasweb normalizes those dynamic flags into its supported
`--filters <JSON>` input. This preserves the manifest-driven dropdown UI
without requiring a fixed set of filter names in the Yasweb CLI.

Optional manifest text/filter fields can be cleared by removing their contents
and saving the task. Runner persists the explicit empty string in the action's
`args` object, so the field remains empty on the next edit instead of falling
back to the manifest's `default_value`. This does not make structurally
required fields (such as task/profile identifiers) optional.


## CRM GUI status selection

When a registered CRM executable uses a config with `gui: true`, Runner requests its live manifest when the External App form is opened. Runner resolves the executable relative to the Runner executable directory and resolves the registered `config_path` to an absolute path before passing it to CRM; this keeps the manifest probe on the same CRM config used by normal task execution. CRM authenticates with its configured credentials/token cache and reads `master/task-drop-down`. The form then shows a Ticket status multi-select when `--report` includes `tickets` (or `all`), and a separate Lead status multi-select when it includes `leads` (or `all`), including when both reports are selected. The options are active status names sorted by the API order. Selected names are passed to CRM and resolved to status IDs before fetching. Leaving a status selection empty means all active statuses for that report. If GUI mode is disabled, these status controls are not included in the manifest.

For manual `runner_config.json` configuration, put the selected status names in the action's `args` map. Use comma-separated names for multiple selections, for example `"--ticket-status": "Open,Follow-up"` and `"--lead-status": "New,Follow-up"`. The names must match the active CRM dropdown labels (case-insensitive). These arguments are optional; omit them or use an empty value to fetch all active statuses. `--ticket-status` applies to `tickets`/ `all`, and `--lead-status` applies to `leads`/ `all`.

The same GUI manifest also exposes an optional multi-select `--branch` list for Ticket and Lead reports. CRM loads active branches from `GET /branches`; Runner displays each branch name and supports selecting multiple branches, Select All, and Clear All. CRM resolves every selected name against the current branch list and fetches each selected branch independently using its `branch_id`, then merges and deduplicates the records before writing the export. This avoids relying on undocumented repeated-query semantics at the CRM API. If no branch is selected, CRM omits `branch_id` and retains the all-branches behavior. For manual CLI or `runner_config.json` use, `--branch` accepts a JSON string array of branch names, codes, or IDs (for example `["North","East, Main"]`) so branch names containing commas remain unambiguous. Existing single-value and comma-separated configurations remain supported.

## Log build provenance

Runner's top-level log and every per-task log contain a session metadata header with Runner's full embedded Git commit, build timestamp/profile/target, process ID, and per-process session ID. The task header also records task ID and task name. When Runner launches a first-party process plugin, the task log records the target executable name/path and the target's independently probed `--build-info` commit. This keeps Runner's host build identity separate from the child executable's build identity. CRM Manager runs inside Runner and therefore uses Runner's process identity.


## CRM Manager data loading and unified Webex users

CRM Manager loads only the CRM Users inventory when the page first opens. Selecting **Webex Users** loads the Webex organization directory and WxCC inventory on demand, then merges WxCC agent attributes into matching Webex users by stable user ID or normalized email. Agent status, site/team details, and Contact Center controls are shown on the unified Webex user row; WxCC agents are not presented as a separate duplicate directory.

Loaded tabs are cached for the current page session. Switching back to an already loaded tab does not issue another inventory request. **Refresh** reloads only the active tab. The Webex license catalog is requested only when the create/provision workflow needs it. The unused Webex organization resources panel and its Locations, Workspaces, and Places requests are removed from the CRM Manager page.

Runner launches protocol-driven backend helper processes without creating extra visible Windows console windows. Standard input/output remain piped to Runner, so the process protocol and diagnostics remain supervised by the parent.

The CRM process contract exposes read-only CRM Users, Ticket, and Lead inventory operations, plus the existing Calls CSV report workflow. Assignment Rules and Facebook Forms are not exposed because no source API contracts have been identified; the UI must not show fabricated data or placeholder counts for these areas. The exact `crm_manager-stable-v6.html` baseline is not currently present in the repository tree, so pixel-level restoration against that artifact requires the original file to be reattached or committed.


### Stable V6 CRM Manager tab navigation

The CRM Manager navigation restores the seven stable-v6 sections in their original order: Assignment Rules, Facebook Forms, Tickets, Leads, Calls, Users & Agents, and API Log. Tickets and Leads use the V6 `task/ticket` and `task/lead` GUI JSON contracts, selected active statuses, date/branch filters, and complete internal offset/limit pagination. Changing a query filter cancels the matching in-flight CRM.exe process and starts a replacement; Tickets, Leads, and Calls have independent request generations. Calls inventory uses the V6 `task/call-log` JSON endpoint with status × branch pagination; the existing `task/download-call-log-data` signed-URL CSV report remains available separately. Assignment Rules use `assignment-rule-groups` list/detail/create/update contracts, and Facebook Forms use the V6 profile-page forms lookup plus toggle-enabled and branch PATCH contracts. Facebook Forms retains the stable V6 page/form identifiers and `social_token: null` header behavior. Webex organization users and WxCC agents remain separate subtabs under Users & Agents.


The **Users & Agents** main section contains two independent subtabs: **CRM Users & Agents** (CRM user inventory) and **WxCC Users & Agents** (WxCC inventory). These inventories are not merged by email or ID. Opening the CRM subtab requests only `/api/crm/users`; opening the WxCC subtab requests only `/api/wxcc/inventory`. Webex organization directory users are not silently mixed into the WxCC agent list. WxCC agent settings and Contact Center status actions operate on the WxCC inventory identities.

## CRM Manager inventory and filter behavior

- CRM Manager renders its content at full available width; wide tables retain horizontal scrolling and keep the Webex/WxCC Actions column visible while scrolling.
- Record-only date, branch, status and local filters are instantiated only for Tickets, Leads and Calls. They are not rendered on Assignment Rules, Facebook Forms, Users or API Log tabs, avoiding Alpine expression evaluation against missing per-tab filter state.
- Calls inventory defaults its start date to the first day of the current local month when CRM Manager initializes. The user can change the date range.
- Ticket status defaults exclude Closed. Closed remains selectable when the user explicitly requests it.
- CRM Users API rows are wrapper objects containing `user` and optional `agent_profile`; CRM Manager reads identity fields from the nested user and branch/team mappings from the associated agent-profile user.
- The Webex Users view loads the SCIM organization directory and WxCC inventory independently, then enriches matching Webex identities with WxCC site/team and Contact Center assignment data by email. SCIM `active=false` takes precedence over an API status string such as `OPEN`, so a disabled identity is not displayed as active.
- CRM user Create/Edit/Bulk Update are routed through the authenticated CRM process using the saved stable V6 contract: POST `/medi-crm/vault/v1/users`, PUT `/medi-crm/vault/v1/users/{id}`, and POST `/medi-crm/vault/v1/task/ticket/agent-profile/{id}`. Browser code calls Runner's local API only; it never receives CRM credentials. Bulk operations reuse the same endpoints per selected user and report per-user outcomes.

## HTTP diagnostics and API Log

- Runner writes sanitized HTTP exchange events to `logs/runner_api.log`; CRM writes source/API events to `logs/crm_api.log`; WxCC Handler writes to `logs/wxcc_handler_api.log`; YASWEB writes to `logs/yasweb_api.log`.
- CRM Manager's API Log tab aggregates the Runner, CRM, WxCC Handler, and YASWEB API event files when those applications are registered.
- Events include method, normalized endpoint path (not signed query strings), HTTP status when available, elapsed time, outcome, response byte counts when supplied by the caller, and error classification for transport failures.
- Full response payloads are redacted and recorded only for the first observed response schema per endpoint or a previously unseen schema variant. Repeated responses with known schemas keep the exchange metadata and replace the body with an omission marker; record counts, array lengths, and ordinary values do not trigger another full payload. New or removed object fields and JSON type changes do.
- Each executable keeps its known response-schema fingerprints in `logs/http-response-schemas.json`. Changed/new schema samples remain subject to the existing response-body size cap.
- Payloads are recursively redacted before persistence. Credentials, tokens, cookies, OAuth codes, passwords, email/phone/contact identifiers, user identity fields, patient identifiers, and signed/download URLs are not written in clear text. Browser CDP response-body collection is disabled; browser network events retain metadata only.
- JSON payloads are retained up to 8 MiB per request/response body. Larger payloads are marked as truncated with original size and a redacted preview. Non-JSON and binary response bodies are represented by size/outcome metadata; downloaded reports remain in their normal report output files and are not duplicated into logs.
- Tasker and CRM Updater currently use local files/Outlook COM/PowerShell rather than a source HTTP client; their operational and fatal errors are written to their application logs. Application entry points log fatal errors before returning.

## CRM user management

- Create a CRM user with the Vault users endpoint and the stable V6 payload fields: first/last name, email, phone, country code, CRM access group, branch/team memberships, Cognito username/password when explicitly supplied, and optional nested agent-profile data.
- Edit uses PUT on the selected user ID. Existing agent profiles are updated separately with POST on the agent-profile ID. IDs are validated by the CRM process before constructing source paths.
- Bulk update iterates selected CRM user IDs and applies only the chosen changes. A failure for one user must not prevent the remaining selected users from being attempted; the UI reports updated and failed counts.
- CRM user write actions must remain behind Runner and the CRM process's existing authenticated API client.

## CRM Manager tab filter coverage

The saved stable V6 filter model is the compatibility reference. The current UI restores the following filter dimensions without changing the server's record ordering:

- Assignment Rules: free-text search, branch, category, type, subtype.
- Facebook Forms: free-text search, branch, status, enabled/disabled.
- Tickets: date range, branches, status, priority, team, agent, creator, assignment type, free-text search. Closed is available but not selected by default.
- Leads: date range, branches, status, priority, team, agent, form, assignment type, free-text search.
- Calls: date range, branches, call status, call type, event type, agent, contact/queue status, duration range, free-text search. The default start date is the first day of the current local month.
- CRM Users: name/email search, user status, agent-profile presence/status, user type, CRM access group, branch, team, updated-date range.
- Webex Users & Agents: name/email search, SCIM identity status, WxCC site, WxCC team.
- API Log: free-text search, HTTP method, errors-only.

Local record filters are applied after the complete paginated inventory has loaded; server-side date, branch and status filters continue to drive source pagination.
