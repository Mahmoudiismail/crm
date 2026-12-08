# GUI API Fetch Mode

## Goal
Add an opt-in `gui` setting to CRM. When enabled, Tickets, Leads, and Users are retrieved through the paginated JSON endpoints used by `crm_manager-v62.html`; when disabled, the existing signed-URL/Base64 fetch flow remains unchanged.

## Agreed request behavior
- Do not send `branch_id`; retrieve records across all branches.
- Send a separate request for every status ID defined in the HTML flow: all five Ticket statuses (including Closed) and both Lead statuses.
- Tickets and Leads retain the configured date range when present.
- Users are loaded from both `/users` and `/task/ticket/agent-profile`, then merged by `user_id`, including profiles whose user record is absent.
- Calls and incomplete-reservation behavior remain on the existing fetch path.

## Implementation
1. Add `AppConfig.gui` as a backward-compatible boolean defaulting to false; include it in Debug output and configuration documentation.
2. Add a dedicated GUI API fetch module with the HTML's headers, offset/limit pagination, total-aware completion, deduplication, 401 token refresh, and explicit failure when pagination cannot be completed.
3. Build Tasker-compatible CSV exports for tickets, leads, and users while retaining the established report filename prefixes; use deterministic headers and stable field mapping.
4. Route only Tickets, Leads, and Users through the new module when `gui=true`; preserve the legacy fetcher for `gui=false`, Calls, and incomplete reservations.
5. Add tests for default/backward-compatible config, query construction (no branch/status filters), pagination, deduplication, user/profile merging, and CSV header/field mapping.
6. Update `md/FETCHER.md` and `md/CONFIG.md`.

## Verification
Run formatting, CRM unit tests, and the CRM release build if the execution environment permits. Review the complete diff against this plan and report any verification that could not be run.
