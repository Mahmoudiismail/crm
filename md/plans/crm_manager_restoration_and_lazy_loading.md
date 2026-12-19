# CRM Manager restoration, unified users, background execution, and on-demand data

## Goals
Restore the CRM Manager experience against the agreed `crm_manager-stable-v6.html` baseline while retaining the Runner-hosted architecture.

## Scope
1. Remove the WxCC Organization Resources section and its associated upper resource panel, plus stop issuing requests used only by that section.
2. Merge Webex Organization Users and WxCC Agents into one Webex Users view. Treat WxCC agent membership/status as attributes of an organization user, not a separate duplicate user list.
3. Restore CRM Manager data areas and their real data sources: Tickets (TKTs), Leads, Facebook, Calls, CRM Users, Webex Users, and other sections present in the stable-v6 baseline. Do not fabricate placeholder rows or counts.
4. Restore the stable-v6 tab structure, table/filter/action layout and responsive behavior. Locate and use the exact stable-v6 source if it exists in repository history/assets; if unavailable, document the missing baseline and avoid claiming pixel parity.
5. Change startup data retrieval to load only the active/initial view and its first page. Fetch subsequent pages only on user navigation/scroll, and fetch other sections only when selected. Cache loaded pages with explicit refresh/invalidation.
6. Launch CRM Manager helper executables/processes without visible console windows on Windows while preserving lifecycle supervision, stdout/stderr diagnostics and shutdown behavior.
7. Add outbound CRM/Webex API request/response diagnostics for calls originating in the UI and backend. Capture method, URL, query, safe headers, request/response bodies, status, duration, pagination and correlation IDs. Redact credentials, cookies, tokens, secrets and sensitive personal fields; cap body size and make logging failures non-fatal.
8. Add regression tests for tab/resource removal, user/agent merge mapping, lazy first-page behavior, page navigation/cache, background process flags, and API log redaction/size limits.
9. Update relevant md documentation and this plan in the same PR.

## Implementation approach
- Audit the current Runner GUI templates, route handlers, frontend scripts, CRM/Webex clients, and process launch paths before changing behavior.
- Trace each CRM Manager data area to its actual existing API/endpoint and distinguish unavailable/unsupported sources from missing UI wiring.
- Preserve existing authentication and API contracts. Do not invent CRM endpoints or response schemas.
- Keep API logging centralized at the HTTP transport boundary where possible, so direct UI-triggered and backend-originated calls are covered without duplicating logs.
- Keep the current Runner log and dedicated CRM Manager log; store full diagnostic records only after redaction and with bounded body sizes.
- Use hidden/no-console process creation only for helper processes that do not require an interactive terminal.

## Verification
- GitHub Actions is the final Rust/PowerShell/format/clippy/test/release verification gate.
- Add targeted tests that assert actual behavior, not only source text.
- Manually review the complete diff against all requirements before considering the PR ready.
- Do not merge the PR as part of this task.
