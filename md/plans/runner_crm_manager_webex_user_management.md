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

1. Extend `wxcc_handler` with Webex organization People listing/create/update, license assignment, and status operations where supported by documented APIs.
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
