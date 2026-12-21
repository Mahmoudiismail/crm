# CRM Manager, User Inventory, and Repository-Wide Diagnostics

## Baseline
- Base branch: `main`
- Base commit: `782c5952737fb82f0ca49b3ee89c4770d2f9fc58`
- Scope: CRM Manager UI/API behavior, CRM and Webex/WxCC user inventory, call-log defaults, ticket status defaults, and source request/response diagnostics across repository applications.

## Goals and requirements

1. Repair CRM Manager's Alpine initialization so record-only filters are never evaluated for non-record tabs. Preserve the seven-tab order and existing lazy-loading behavior.
2. Correct CRM Users & Agents field mapping using the actual CRM user and agent-profile response shape. Display available name, email, branch, team, agent state, and identifiers without fabricating values.
3. Make the Call Logs default start date the first calendar day of the current local month. Keep the end date and all date filters editable; derive the default at runtime.
4. Exclude the Closed ticket status from the default selected status IDs. Keep Closed available as an explicit on-demand filter.
5. Audit filters across Assignment Rules, Facebook Forms, Tickets, Leads, Calls, CRM Users & Agents, and API Log. Ensure filters are tab-safe, consistently initialized, and applied at the correct client/server boundary without changing source-defined ordering or silently dropping records.
6. Correct Webex/WxCC user status and Site/Team mapping. Disabled identities must not be represented as open/active agents. Resolve Site and Team from the actual WxCC user detail/relationship data and inventory catalogs; preserve unknown/missing values as clearly unavailable.
7. Port CRM user create, edit, and bulk update from the saved stable V6 implementation. Its existing source documents the authenticated endpoints and payload contract: POST `/medi-crm/vault/v1/users`, PUT `/medi-crm/vault/v1/users/{id}`, and POST `/medi-crm/vault/v1/task/ticket/agent-profile/{id}`. Route all writes through the CRM process and preserve its auth context; do not send CRM credentials or source requests directly from browser JavaScript.
8. Capture source API request/response diagnostics for every application and relevant API transport, including successful responses, HTTP failures, transport failures, timeouts, and cancellations. Include method, sanitized URL/query, safe headers, request/response bodies, status, duration, outcome, pagination and correlation ID where available. Apply bounded capture and structured redaction before persistence. Never log credentials, authorization material, cookies, secrets, or sensitive personal/clinical fields.
9. Ensure runtime errors are visible in the owning application's log and Runner's task/application logs, with actionable context and preserved error propagation. Logging failures must not mask the original operation result.
10. Make CRM Manager use the full available viewport rather than the Dashboard's constrained content width. Correct horizontal overflow and ensure user-table actions remain reachable on narrow screens.

## Implementation approach

### A. Source and contract audit
- Inspect CRM Manager templates, Alpine component, Runner routes/handlers, CRM process operations, CRM GUI fetcher, Webex SCIM client, WxCC inventory/detail mapping, and shared HTTP clients in CRM, YASWEB, Tasker, WXCC Handler, and Runner.
- Trace the real response schemas and mutation contracts before modifying mappings or adding writes.
- Inventory all outbound HTTP request/response paths repository-wide. Identify centralized transport boundaries and exceptional paths (streaming/download/auth/process bridge).
- Preserve existing process isolation, authentication ownership, API scopes, cancellation semantics, and pagination behavior.

### B. CRM Manager UI and data behavior
- Guard record-only filter markup with conditional rendering or equivalent safe tab-scoped initialization; never rely on `x-show` to prevent evaluation of invalid Alpine expressions.
- Fix CRM user normalization using observed `users` and `task/ticket/agent-profile` merged objects.
- Correct Webex/WxCC status precedence and Site/Team joins using canonical IDs and catalog/detail responses.
- Set Call Logs `from_date` dynamically to month start.
- Remove Closed from the initial ticket status selection, but retain the option for deliberate selection.
- Review filters on each tab, including branch/team/agent/status/type/date and applicable rule/form filters; preserve current semantics and source ordering.
- Set CRM Manager's page container to full width/height available from the application shell and make wide tables horizontally scrollable with accessible action columns.

### C. User management boundary
- The saved stable V6 source at `logs/crm_manager-stable-v6.html` on branch `logs/upload-yasweb-log` documents the CRM user write contract and is the compatibility reference.
- Create: POST `/medi-crm/vault/v1/users` with first/last name, email, phone, country code, branch/team IDs, CRM access group, Cognito fields, `also_create_agent`, and nested `agent_profile`.
- Edit: PUT `/medi-crm/vault/v1/users/{id}`; when an existing agent profile is present, update it using POST `/medi-crm/vault/v1/task/ticket/agent-profile/{id}`.
- Bulk updates are performed per selected CRM user through those same authenticated operations, with per-user success/failure accounting. Keep user IDs validated and do not send credentials from the browser.
- Preserve existing verified Webex SCIM and WxCC assignment mutation flows.

### D. Diagnostics and error visibility
- Introduce or extend a shared structured HTTP diagnostic facility at each owning application's transport boundary.
- Record request start and terminal outcome even when no HTTP response exists. Include request ID/correlation ID and cancellation/timeout classification.
- Capture full diagnostic payloads only after recursive key/value redaction and bounded serialization. Redact authorization, cookies, tokens, passwords, API keys, personal identifiers, contact details, and health/clinical data. Do not persist unredacted raw bodies as a fallback.
- Keep per-application logs in the executable-adjacent `logs/` directory and retain Runner's general and CRM Manager-specific logs. Ensure API Log UI can surface actionable failures without exposing sensitive payloads.
- Preserve structured error context through process boundaries and make sure each executable logs errors before returning failure.

### E. Regression tests
- Add behavioral tests for Alpine tab switching/filter access, default ticket statuses, call-log month-start date, CRM user mapping, Webex disabled status and Site/Team mapping, and full-width/overflow markup.
- Add tests for request/response capture on success, HTTP error, network error, timeout and cancellation; verify redaction, body caps, correlation IDs, and non-fatal logging failure behavior.
- Add application-level tests for error visibility and process transport propagation.
- Add tests for CRM mutation gating: no unsupported CRM write route or speculative operation is exposed when the contract is absent.

### F. Documentation and verification
- Update relevant operational docs under `md/` alongside every code/config/script change, including architecture, Runner/CRM Manager, CRM/WXCC handler, and logging guidance.
- Run focused Node tests and repository-required Rust/Clippy/format checks through GitHub Actions after implementation and manual diff review.
- Do not claim a check passed unless its GitHub Actions result confirms it.
- Do not merge the PR as part of this task.

## Known constraints and initial findings
- Current main contains a CRM Manager Alpine component whose record/local filter maps only define Tickets, Leads and Calls, while hidden tab controls still bind to those maps. This explains the reported undefined-property errors.
- Current ticket defaults include the Closed status ID.
- Current CRM user list operation is read-only and merges the CRM `users` and `task/ticket/agent-profile` collections. The saved stable V6 UI contains the mutation contract, which this remediation is porting into the authenticated CRM process rather than retaining direct browser-to-source calls.
- Current CRM API log records request metadata and byte counts but do not preserve request/response bodies; this is insufficient for the requested diagnostics.
- Existing Runner CRM Manager logging redacts sensitive fields but currently records request/response bodies only as omitted-byte metadata.
- Webex organization users (SCIM) and WxCC users are distinct resource models and must not have status/site/team semantics conflated.

## Completion criteria
- Every requirement above is implemented or explicitly blocked by a documented missing authoritative API contract.
- All new regression tests pass in GitHub Actions.
- The full final diff is reviewed against the original user request and this plan.
- No secrets or sensitive personal/clinical data are written to diagnostic files.
- The PR remains open and unmerged pending user review.
