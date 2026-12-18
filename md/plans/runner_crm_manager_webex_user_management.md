# Runner CRM Manager and WebEx User Management — Execution Plan

## Approved architecture

- CRM Manager is a new section inside the existing Runner GUI. It is not a separate executable or Cargo package.
- `crm.exe` remains the sole owner of CRM authentication, token lifecycle, CRM API access, CRM user operations, and existing CRM reporting behavior.
- `wxcc_handler.exe` remains the sole owner of Webex OAuth, Webex APIs, organization user and license operations, and Webex Contact Center provisioning.
- `runner.exe` owns the local UI, request coordination, process lifecycle, operation presentation, and existing scheduling/application-management features. It must not read, store, or implement CRM/Webex credentials or API calls.
- Preserve the existing local JSON storage decision for WXCC Handler V1. Do not introduce DPAPI or move token storage without a separate user decision.

## Repository constraints

- Follow `AGENTS.md` and `md/AI_DOC_POLICY.md`.
- Keep one feature branch and one pull request; never commit directly to `main`.
- Keep existing CLI and process-manifest behavior backward compatible.
- Use documented Cisco Webex and Webex Contact Center APIs only; do not use browser automation or undocumented endpoints.
- Never expose credentials, tokens, authorization codes, or secrets in arguments, stdout, or logs.
- Keep owned JavaScript as source assets and embed/install through the repository's ScriptManager and `include_str!` rules.
- CI is the verification authority; do not claim local Cargo checks were run.

## Phase 1 — Process contracts and backend capability audit

1. Inspect current CRM auth/API modules, CRM GUI fetcher, WXCC OAuth/config/data modules, AppManifest/process execution support, and existing Runner process helpers.
2. Identify supported CRM user endpoints and documented Webex People, licensing, and WxCC provisioning endpoints/scopes before exposing operations.
3. Define versioned JSON request/response envelopes for backend commands. Use stdin for request payloads and stdout for exactly one structured response; route diagnostic logs to stderr/files. Include request IDs, structured error codes/messages, bounded timeouts, and explicit command allowlists.
4. Preserve existing CLI subcommands and `--manifest` output. Interactive Webex OAuth remains owned by WXCC Handler and is launched through its existing login flow.
5. Add process contract and redaction tests before integrating UI operations.

## Phase 2 — CRM backend

1. Reuse the existing CRM authentication, token refresh/cache, HTTP client, and API implementation; do not relocate them into Runner or create a second authentication implementation.
2. Add a narrow CLI/process command surface for CRM user listing and only those create/update/status operations verified against existing API contracts and permissions.
3. Preserve existing report commands, configuration semantics, DPAPI token-cache behavior, and output compatibility.
4. Add behavioral tests for request parsing, auth reuse, pagination, errors, and secret redaction.

## Phase 3 — Webex/WXCC backend

1. Extend `wxcc_handler` with organization-wide Webex identity listing and user lifecycle operations using the official SCIM 2.0 Users API as the preferred interface. Use the legacy People API only for a documented capability that SCIM does not provide and only after explicit compatibility review. Implement license assignment through the documented Licenses API where supported.
2. Add retrieval of Sites, Teams, Desktop Profiles, Multimedia Profiles, and Skill Profiles, and agent provisioning/update/status operations where supported.
3. Keep OAuth, refresh, scopes, API calls, and local JSON config entirely inside WXCC Handler.
4. Do not assume every profile or status action is supported: verify endpoints, payloads, scopes, and tenant/API capability first; clearly report unsupported operations.
5. Add API contract, pagination, retry/rate-limit, partial failure, and secret-redaction tests.

## Phase 4 — Runner UI foundation and Alpine.js conversion

1. Add a CRM Manager navigation item to the existing desktop and mobile sidebars.
2. Bundle Alpine.js locally; do not introduce a CDN runtime dependency.
3. Convert all existing Runner views and interactions (Dashboard, Applications, Raw Tasks/Task Groups, System Status, Working Hours, forms, modals, notifications, validation, dynamic previews, and navigation) to the Alpine-based interaction model.
4. Keep Rust responsible for HTTP routing, validation, persistence, scheduling, and process execution.
5. Preserve all current Runner behavior and existing routes unless a compatibility-preserving API route is needed.

## Phase 5 — CRM Manager UI and orchestration

1. Add CRM Users and Webex Users tabs with independent filters; Webex Users must represent all organization users, not only WxCC agents.
2. Add Create targets: CRM Only, Webex Only, and Both. Webex creation includes WxCC agent provisioning in the same workflow when selected/required.
3. Add individual edit, selection-based bulk update, filtered export, and independently displayed CRM/Webex/WXCC status.
4. Add operation tracking with per-system step state. For uncertain outcomes/timeouts, query remote state before retrying creates. Retry only failed/unknown steps; never repeat a confirmed successful step.
5. Preserve modal form values on partial failure, keep the modal open on failure, and allow outside-click dismissal.
6. Runner coordinates processes only; it must not implement either backend's authentication or API calls.

## Phase 6 — Regression, documentation, and release readiness

1. Add tests for process lifecycle, malformed/oversized JSON, timeouts, structured errors, output/log separation, secret redaction, operation tracking, and retry behavior.
2. Add regression tests for existing CRM report commands, WXCC OAuth login/refresh, Runner scheduling, app management, and existing GUI routes.
3. Update operational docs under `md/` in the same change, including Architecture, Application Summary, CLI, Config, Build, Runner, WXCC Handler, and Testing as applicable.
4. Review the complete diff against the original request and this plan.
5. Run repository GitHub Actions CI for formatting, affected package Clippy/tests/release builds, and script syntax checks. Report only checks that actually ran and passed.

## Acceptance criteria

- No `crm_manager.exe` or `crm_manager` Cargo package is added.
- CRM authentication/API logic and CRM tokens remain in CRM.
- Webex OAuth/API logic and Webex tokens remain in WXCC Handler.
- CRM Manager appears as a new Runner sidebar section and uses the existing Runner server.
- Existing Runner, CRM reporting, and WXCC OAuth/data-collection workflows remain compatible.
- Backend commands use a versioned structured process contract and never pass secrets in command-line arguments.
- User-management capabilities are exposed only where the underlying documented APIs and tenant permissions support them.
- One feature branch and one PR contain the plan, code, tests, and operational documentation.

## Phase 1 audit findings (repository inspection)

### Existing process and UI infrastructure

- Runner already has a local Tokio TCP HTTP server with explicit request-size limits, route dispatch, static JavaScript asset serving, and a process execution layer.
- Existing external-app execution in `apps/runner/src/runner/engine/process.rs` captures stdout/stderr for task logs, but it does not provide a stdin request channel or parse a structured response. It must not be reused unchanged as the CRM Manager RPC transport.
- Runner probes application manifests with `--manifest`; this is a separate discovery protocol and must remain unchanged.
- CRM exposes a library crate (`crm_app`) as well as the existing `crm` binary. Its current CLI supports report fetching and a hidden `--manifest` path. CRM GUI user data retrieval already exists in `crm::gui_fetcher`, so Phase 2 must inspect and reuse its API client/auth flow rather than create another login path.
- WXCC Handler currently exposes `config`, `auth`, and `data` command groups plus Runner's `--action` manifest interface. OAuth login opens the browser and completes through its existing loopback callback; that interactive path must remain intact.
- WXCC Handler's current data API client is scoped to configured Cisco Contact Center API base URL and organization ID. It is not evidence that Webex People/licensing APIs or every provisioning operation are already implemented.
- Runner's GUI assets are under `apps/runner/src/runner/assets/js/` (`api.js`, `common.js`, `forms.js`, `notifications.js`, `validation.js`). The shared layout currently loads Tailwind from a browser CDN. The Alpine conversion therefore needs a local vendored/bundled asset and a full view-by-view migration; adding Alpine only to the new page would not meet scope.

### Contract implementation decision

Add a dedicated backend process mode to each owning executable rather than changing the existing task-runner execution protocol:

- Invocation: a fixed, non-secret command-line switch identifying the process mode; the JSON request itself is written to child stdin.
- Request: one UTF-8 JSON document, bounded to 2 MiB, with `protocol_version: 1`, `request_id`, and a typed `operation` plus operation-specific `payload`.
- Response: exactly one UTF-8 JSON document on stdout with `protocol_version: 1`, the same `request_id`, and either `ok: true` with typed `data`, or `ok: false` with a stable `error.code` and safe `error.message`.
- Diagnostics: tracing/log output goes to stderr and configured log files only. The process mode must not print banners, progress, tokens, authorization codes, or raw API bodies to stdout.
- Lifecycle: Runner enforces a bounded per-operation timeout, closes stdin after writing, drains stdout/stderr concurrently with independent output caps, checks exit status, validates the response envelope and request ID, and treats timeout/invalid response as an unknown outcome for mutations.
- Security: operation names are allowlisted; reject unsupported protocol versions, malformed JSON, trailing extra documents, missing/oversized request IDs, and oversized payloads. Never put credentials or tokens in command-line arguments or response diagnostics.
- Compatibility: keep existing CRM report CLI, WXCC subcommands, WXCC `--action`, and both applications' `--manifest` behavior unchanged. Existing interactive OAuth login is not converted into a non-interactive JSON operation.

### Audit limitations / next verification

- The current source inspection confirms CRM's GUI fetcher and WXCC's existing API client, but does not yet establish authoritative endpoint/payload/scope support for CRM user mutations, Webex People/licensing, or WxCC provisioning. Those operations remain gated on inspecting the exact existing request builders and official API contracts; no unsupported endpoint will be invented.
- The shared protocol module and initial CRM process operation are implemented. Runner's backend transport and read-only CRM users route are also implemented. WXCC integration and the UI are still pending; no compile/test/CI verification has been performed.

### Additional backend capability findings

- CRM's current GUI user export is a read path: it requests the `users` resource and `task/ticket/agent-profile`, paginates with offset/limit, refreshes Cognito authentication on HTTP 401, and merges users with agent profiles before CSV export. This is reusable evidence for CRM user listing, but it is not evidence of CRM create/update/activate/deactivate support.
- CRM's current GUI fetcher also contains authenticated `/branches` and task status dropdown reads. These are report-form metadata endpoints, not user-management mutation contracts.
- WXCC Handler currently collects organization-scoped `v2/site`, `v2/team`, `v2/skill-profile`, `v2/user`, and `v2/contact-service-queue` resources, and enriches selected user/queue/team relationships through detail endpoints. This establishes existing WxCC data collection coverage, not Webex Control Hub People or license assignment support.
- Existing WXCC API client is read-only in the inspected implementation (`GET` list/detail helpers). No generic mutation method or People/licensing client was found in the inspected modules.
- Consequently, the first safe backend increment is read-only user inventory through the owning processes, while mutation endpoints remain blocked until exact official API paths, payloads, OAuth scopes, and tenant permissions are confirmed.

### Current implementation progress (December 18, 2026)

- Added the shared `src/process_contract.rs` protocol module and exported it from `src/lib.rs`.
- Added CRM's hidden `--process-request` mode with the allowlisted read-only `crm-users-list` operation. It reuses the existing Cognito authentication and GUI user fetcher, accepts the registered `--config` override, and emits one structured response without moving CRM credentials into Runner.
- Added Runner's dedicated bounded backend-process transport. It writes JSON to stdin, reads stdout/stderr concurrently, enforces output limits and a timeout, validates response correlation, and supports the registered app config path as a separate CLI argument.
- Added `GET /api/crm/users`, which resolves the CRM executable and config from Runner's `registered_apps` and returns the structured inventory response.
- WXCC Handler process mode, CRM Manager UI, Alpine.js conversion, user mutations, and remaining regression/documentation work are not implemented yet.
- GitHub Actions have intentionally not been run; the user requested that CI be deferred until all implementation work is complete. No local Cargo tests or Clippy checks were run.

### Shared protocol module status

- Added `src/process_contract.rs` and exported it from `src/lib.rs`.
- Added request/response structs, strict request parsing, a 2 MiB request limit, request ID and operation validation, response correlation/shape validation, and compact response serialization.
- Added unit tests for valid requests, malformed/multiple JSON documents, oversized input, unsupported versions, invalid operation names, response correlation/shape, and output serialization.
- Updated `md/ARCHITECTURE.md` to describe the shared protocol primitives and explicitly state that executable integrations are not yet active.
- Verification is pending: the repository's GitHub Actions must compile and run these tests. No local Cargo test or Clippy run was performed.

### Official Webex API verification (December 2026)

- Cisco's current Webex Admin documentation explicitly recommends SCIM 2.0 for user/group management, provisioning, and maintenance instead of the legacy People API. The Webex backend design is therefore updated to prefer SCIM 2.0 rather than assuming People API is the primary CRUD interface. The official SCIM Users reference is linked from the People API documentation.
- The legacy People API documentation states that listing all organization users requires `spark-admin:people_read`; legacy create/update/remove requires `spark-admin:people_write` and `spark-admin:people_read`. These scopes are not interchangeable with the Contact Center scopes.
- Webex Admin documentation identifies `spark-admin:licenses_read` for organization license inventory and describes license assignment to users. SCIM-created users should be licensed using the Licenses API; the current documentation recommends its PATCH method for bulk license operations.
- Administrative scopes require an authorizing user with the corresponding organization administrator role; adding a scope does not elevate the user's role.
- The current WXCC Handler config stores an explicit scope list, so the exact scopes needed by SCIM, license inventory/assignment, and Contact Center provisioning must be verified and surfaced in configuration guidance before the OAuth integration is changed. Do not silently broaden scopes or assume the existing token has them.
- Webex documentation also warns that Directory Connector-synchronized accounts have restrictions on create/delete and user attribute updates through the legacy People API. The final operation behavior must account for directory-synchronized tenants and report unsupported mutations rather than retrying blindly.

### Phase 2 progress — CRM read-only inventory slice

Implemented on the existing feature branch:

- Added public `gui_fetcher::list_crm_users`, reusing the current paginated CRM `users` and `task/ticket/agent-profile` endpoints, Cognito token refresh behavior, and user/profile merge logic.
- Refactored the existing GUI Users report path to call the same helper, avoiding two implementations of the same inventory query.
- Added hidden `crm.exe --process-request` mode. It reads the shared version-1 request envelope from stdin and emits one structured response to stdout.
- Added the allowlisted `crm-users-list` operation. It loads the configured CRM settings, requires GUI API mode, authenticates through the existing Cognito implementation, persists authentication refreshes, and returns the merged user inventory plus count.
- The operation currently accepts an empty payload only. Unknown operations and non-empty payloads return stable structured errors. Runtime failures return a safe generic message; no credentials or raw API response bodies are included in the response.
- Existing report CLI and `--manifest` paths are preserved.

Not yet implemented: Runner's stdin/stdout transport, response/output caps and timeout enforcement; CRM create/update/status mutations; WXCC/Webex process mode; UI; CI verification. No tests have been run for these commits yet. CRM user inventory implementation remains source-level only until GitHub Actions compiles and executes the test suite.

### Runner transport foundation progress

- Added `apps/runner/src/runner/engine/backend_process.rs` as a transport separate from task execution.
- It serializes and validates the shared request, invokes the owning executable with the fixed `--process-request` switch, sends JSON through stdin, and drains stdout/stderr concurrently.
- Response capture is bounded (16 MiB stdout, 64 KiB stderr); request size is bounded by the shared 2 MiB contract.
- It enforces a caller-supplied timeout, validates the response JSON and request ID, and reports timeout/invalid-response/process failures with `outcome_unknown=true` so future mutation flows cannot blindly retry.
- Added unit coverage for pre-spawn request validation, response correlation, and bounded output capture.
- Exported the module from Runner's engine module. It is not yet connected to a configured CRM executable, HTTP route, or UI; executable resolution and orchestration remain the next integration step.


### Phase 3 progress — WXCC process integration (December 18, 2026)

- Added `wxcc_handler --process-request` while preserving the existing CLI subcommands, `--action`, and manifest behavior.
- Added `wxcc-inventory` using the existing regional Contact Center API client and token refresh implementation. It returns Sites, Teams, Skill Profiles, WxCC Users, and Contact Service Queues as JSON.
- Added a separate `webex-org-users-list` operation using the official Webex SCIM 2.0 endpoint `/identity/scim/{orgId}/v2/Users`. It requires the explicitly configured `Identity:SCIM` scope and handles SCIM pagination.
- Added `webex-licenses-list` using the official Webex Admin `GET /v1/licenses` endpoint. It requires `spark-admin:licenses_read` and an authorized administrator.
- Added Runner routes `GET /api/wxcc/inventory`, `GET /api/webex/users`, and `GET /api/webex/licenses`; both launch the registered WXCC Handler with its configured path and the shared process contract.
- Added a CRM Manager page, sidebar entry, local Alpine.js runtime, and Alpine component for inventory display, filters, CSV export, Webex identity create/edit/status, license assignment, and WxCC user assignment.
- CRM remains read-only at this point. Existing repository evidence confirms the current CRM GUI user fetcher is a read path; no supported CRM user mutation contract has been established.
- Webex license assignment and WxCC user assignment operations are implemented with verified endpoint paths/scopes; remaining work is deeper regression coverage and end-to-end verification.
- GitHub Actions remain deferred per the user's instruction. No local Cargo tests or Clippy checks were run in this session.


### Phase 3 progress — Webex SCIM user lifecycle

- Added `webex-user-create`, `webex-user-update`, and `webex-user-status` allowlisted operations inside `wxcc_handler`.
- Create validates email and full name, applies the documented project name split rule, checks for an existing SCIM username, and returns a no-change duplicate result rather than modifying an existing user.
- Update permits only first name, last name, display name, and title. Status changes only the SCIM `active` attribute. Both use SCIM PATCH rather than replacing the full resource.
- SCIM reads require `identity:people_read` or `identity:people_rw`; SCIM writes require `identity:people_rw` and reuse WXCC Handler token refresh/config ownership. Runner receives no Webex token and passes only structured operation payloads over stdin.
- Added Runner POST routes `/api/webex/users/create`, `/api/webex/users/update`, and `/api/webex/users/status`. Backend timeout/transport failures preserve `outcome_unknown`; Runner does not automatically retry mutations.
- Added unit tests for SCIM organization URL construction and the project-specific full-name split.
- Still pending: CRM user mutations (no supported API contract identified), Alpine conversion of every legacy Runner page/form, bulk multi-user operations and durable operation history, final regression tests, and CI.


Webex license authorization note: Cisco's current Licenses API reference requires `spark-admin:licenses_read` for license inventory and `spark-admin:people_write` for assigning/updating users' licenses. The license assignment request schema and full endpoint contract are not yet implemented in this branch; do not substitute a guessed `spark-admin:licenses_write` scope or send an unverified payload.

### Phase 3 progress — Webex licenses and WxCC assignment (December 18, 2026)

- Added Webex license assignment through `PATCH /v1/licenses/users`, using the exact per-license `id` and `operation: add` payload. The backend validates selected license IDs against the organization's current catalog and requires `spark-admin:people_write` plus `spark-admin:licenses_read`.
- HTTP 206 is treated as partial success, not a total failure. The response body is preserved and marked `verification_required` because Cisco documents that the assignment response may still show the user's previous licenses; readback is required.
- Expanded WxCC inventory with v2 Agent/Desktop Profiles and Multimedia Profiles.
- Added complete WxCC user detail reads and assignment updates. The update reads the existing user resource first and sends a full-resource PUT, preserving fields omitted by the UI. Supported assignments: Site, Teams, Skill Profile, Agent/Desktop Profile, Multimedia Profile, Contact Center enabled, Agent capabilities, Supervisor capabilities.
- Added a guard that Contact Center cannot be enabled unless Agent or Supervisor capabilities are enabled in the same update.
- Added Runner routes and CRM Manager controls for Webex license assignment and WxCC user assignments. The UI keeps failures visible and does not automatically retry uncertain writes.
- CRM user create/update/status remains unavailable because the current CRM implementation only exposes a supported user inventory read path.
- Still pending: Alpine conversion of all legacy Runner pages and forms (the runtime is now locally bundled and shared shell/toast navigation migrated), complete per-user multi-system operation tracking/partial success orchestration, additional verification tests, and CI.


### Phase 4 progress — Local Alpine foundation and CRM Manager actions

- Vendored Alpine.js 3.17.6 locally and added its MIT license notice. Runner serves it from its managed scripts directory; no Alpine CDN request is used.
- Moved shared mobile navigation state and toast display into Alpine. CRM Manager uses Alpine for inventory tabs, filters, create/edit/license dialogs, Webex lifecycle actions, WxCC assignment editing, and CSV export.
- Added an integrated Webex-to-WxCC creation workflow: SCIM identity create/duplicate check, license assignment, synchronization polling, WxCC detail fetch, then Site/Team/Profile/capability update. If synchronization is not visible after the polling window, the workflow remains pending and exposes a read-only Check Sync action rather than repeating the license write.
- The full conversion of legacy Dashboard, Applications, Working Hours, Task Groups, Tasks, Steps/Actions, dynamic manifests, and schedule/preview forms is still in progress. Existing `forms.js` remains active until those behaviors are migrated without regression.


### Phase 3 progress — Current granted scope coverage (December 18, 2026)

- Reconciled SCIM authorization with the actual scopes in the supplied wxcc_config.json screenshot. The handler now checks identity:people_read / identity:people_rw; it no longer requires an ungranted Identity:SCIM scope.
- Added organization-wide Webex Admin catalog reads for Locations, Workspaces, and Places using spark-admin:locations_read, spark-admin:workspaces_read, and spark-admin:places_read.
- Added process operations webex-locations-list, webex-workspaces-list, and webex-places-list, plus Runner GET routes /api/webex/locations, /api/webex/workspaces, and /api/webex/places.
- Webex Admin pagination follows Cisco's RFC 5988 Link rel="next" header and accepts only HTTPS links on webexapis.com.
- Documented the visible scope-to-operation matrix. The legacy Workspace Locations API is deprecated; the handler uses Locations and locationId. spark:kms is not used by the current user-management workflow and no KMS API has been added.
- Added a unit test for safe Webex pagination-link parsing. CI remains deferred until the full Runner UI migration and remaining regression work are complete.


### Phase 4 progress — Full Runner Alpine interaction migration

- Confirmed Alpine.js 3.17.6 is bundled locally and served through Runner's ScriptManager asset route; no CDN runtime dependency exists.
- Migrated shared navigation and toast state, dashboard status polling, task schedule row add/remove/change, step and action add/remove, action type switching, app selection, dynamic manifest inputs, dependency evaluation, mapped date arguments, multilist controls, task preview updates, and form serialization/submit validation to Alpine directives and Alpine-managed functions.
- Removed direct DOM addEventListener bindings from the Runner-owned common, API, notification, validation, and task form scripts.
- Removed inline onclick/onchange/onsubmit HTML event attributes from Runner templates. Confirmations and submit behavior now use Alpine directives.
- Added a CRM Manager read-only Webex organization resource panel for Locations, Workspaces, and Places, backed by the newly exposed Runner routes. The catalog panel refreshes independently alongside CRM users, Webex identities/licenses, and WxCC inventory.
- Clarified in the UI that CRM user management remains read-only until a supported CRM write API contract is verified.
- Added Node tests that guard the Alpine migration, reject legacy inline event attributes/direct DOM listeners, and verify every locally referenced JavaScript asset has a Runner route. Ran JavaScript parser checks against all seven Runner JavaScript assets (common, api, notifications, validation, forms, crm-manager, Alpine runtime); all parsed successfully. These checks are not a browser integration test or Rust compilation.

### Remaining release verification

- Run GitHub Actions after the source and documentation review is complete. Do not claim Rust compilation, Clippy, or Rust unit tests passed until the workflow reports success.
- Review process transport timeout/unknown outcome handling, WXCC scope gates, SCIM and Webex Admin pagination, license partial-success verification, and WxCC full-resource update preservation.
- Verify the end-to-end UI in a browser: all legacy pages, responsive navigation, schedules, dynamically inserted step/action controls, dynamic manifests, previews, CRM Manager catalog display, and Webex-to-WxCC provisioning.
- CRM create/update/activate/deactivate and CRM-only/Both create targets remain intentionally unavailable until a supported CRM user mutation contract is found and verified.
