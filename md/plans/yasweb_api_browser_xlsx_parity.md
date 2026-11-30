# Yasweb API XLSX and Browser Export Parity

## Goal
Make API-generated XLSX files follow the Browser export worksheet layout so downstream consumers such as Tasker read the same header row, while retaining the server-defined column order from MIS `displayOrder`.

## Scope
- Preserve the server-defined column order by applying the `displayOrder` values returned in `GetreportColumns` (ascending, missing values last); do not alphabetize or invent a different order.
- Keep the existing visibility behavior for hidden columns and the existing serial-number handling, while ensuring a server-provided serial column remains in its server-defined position.
- Match the Browser worksheet's row layout: leading blank row; hospital, report, and date-range metadata rows; blank separator; header row; report data; blank separator; footer with export timestamp and employee ID.
- Apply compatible worksheet name, merged metadata/footer cells, header/data/footer formatting, column sizing, and freeze panes.
- Use only metadata already available from the authenticated API session, selected report, and resolved filters. Do not invent hospital names or date values.
- Preserve API report cell values and row order without transforming the returned data.
- Add regression coverage proving the Browser-compatible header offset is readable by Tasker's current `rows().nth(4)` extraction and that server column order is retained.
- Update Yasweb operational documentation.

## Non-goals
- No changes to API query semantics, report filters, returned data, Browser automation, Tasker extraction offsets, or Diagnostic Recorder behavior.
- No attempt to guarantee API and Browser data equality when exports occur at different times.

## Verification
- Run formatting, Yasweb tests, Tasker tests, and applicable Clippy checks.
- Inspect the final diff for column-order preservation and metadata provenance.
- Keep the work on a dedicated follow-up branch and PR; do not modify or merge `main`.
