# GUI Status Selection and Tasker Team Handling

## Goal
Expose live CRM status choices in Runner's manifest-driven GUI for GUI-mode Leads and Tickets, then make Tasker treat a populated Team column in GUI exports as authoritative while retaining legacy assignment for rows whose Team is blank.

## Agreed behavior
- When CRM config has `gui: true`, the CRM manifest obtains active status values from `GET /master/task-drop-down` using the existing Cognito authentication and CRM request headers.
- Runner displays a separate multi-select status list when `--report` includes `tickets` or `leads`; values and labels are the API status names, and display order follows the API `order`; CRM resolves selected names to IDs at fetch time.
- Ticket status values are read from the `status` dropdown group for a ticket/task mode; Lead status values are read from `mode: lead`. Call-log status values are not treated as Ticket statuses. Inactive values are excluded. Do not expose call-type or unrelated dropdown values.
- The selected status names are passed to CRM, resolved to their current API IDs, and only those statuses are fetched. The existing all-status behavior remains the fallback for direct/legacy CLI invocations that omit the new status arguments; the non-GUI fetch path remains unchanged.
- GUI exports are identified by their existing `ticket_report_gui_` / `lead_report_gui_` filename prefixes.
- In GUI ticket rows, a non-empty Team value is authoritative: do not recalculate assignment/position from users or assignment settings. If Team is blank, run the existing assignment logic for that row only.
- In GUI lead rows, preserve a non-empty Team value. If Team is blank, use the existing Assignee-to-primary-team lookup for that row only.
- Non-GUI files retain their current behavior.
- For GUI rows with a populated Team, bypass legacy assignment/enrichment and legacy branch/category/date filters; use the supplied Team for downstream grouping. For GUI rows with blank Team, run the complete legacy row-processing path. Keep duplicate protection and required output metadata. Non-GUI files retain the complete legacy path.

## Implementation
1. Extend CRM status retrieval to parse the dropdown response safely, select active `status` values by mode, and expose the values in the dynamic process manifest when GUI mode is enabled.
2. Add CLI arguments for selected Ticket and Lead status names, pass them through `run_once` to the GUI fetcher, resolve them to current IDs, and use those IDs instead of hardcoded status arrays when supplied.
3. Update Runner/manifest documentation and CRM fetcher/config documentation to describe dynamic status options and selection behavior.
4. Update Tasker's GUI ticket and lead processing paths to honor non-empty Team values and apply legacy assignment only to blank-Team rows.
5. Add regression tests for dropdown filtering/order, selected status query construction, GUI ticket populated/blank Team mixed rows, GUI lead populated/blank Team mixed rows, and unchanged non-GUI behavior.
6. Update `md/TASKER.md`, `md/RUNNER.md`, `md/FETCHER.md` (or the current CRM fetcher guide), and `md/ARCHITECTURE.md` where the operational behavior is documented.

## Verification
Run formatting, focused CRM and Tasker tests, the relevant Runner tests, and the applicable package builds. Review the complete PR diff against the original request and this plan. Report any verification that cannot be run; do not claim unexecuted checks passed.


## GUI Ticket CSV source-field preservation

- CRM writes only fields present in the GUI ticket API response. It does not define friendly column names, add compatibility columns, or select a fixed set of ticket fields.
- Nested objects are flattened into dotted field paths; arrays and empty objects are preserved as compact JSON values. The CSV uses the union of fields across all fetched tickets, leaving cells blank where a field is absent from an individual ticket.
- Tasker recognizes raw API field paths for ticket ID, assignee, type, subtype, category, branch, creation date, and assigned team. It normalizes the corresponding headers only in Tasker's processed report; the CRM source CSV remains untouched.
- Tasker continues to own report visibility and removes internal ticket identifiers, assignee, due-date, SLA, and follow-up fields from final outputs and ticket attachments.
