# Fetcher Service

Implementation: `src/crm/fetcher.rs`

## Overview

Fetcher retrieves report metadata JSON from CRM endpoints using the Cognito bearer token.

## Report Definitions

- `tickets` -> endpoint `task/download-ticket-data` + `type=ticket_report`
- `calls` -> endpoint `task/download-call-log-data`
- `leads` -> endpoint `task/download-lead-data` + `type=lead_report`
- `users` -> endpoint `users/download-user-data` (Direct Base64 response)
- `incomplete_reservation` -> endpoint `task/bulk-ticket` (Executes bulk patch operation instead of downloading file)

## GUI API mode

The optional CRM config field `gui` selects the extraction engine for Tickets, Leads, and Users:

- `false` (default, including older config files): retain the existing signed-URL ticket/lead flow and Base64 users flow.
- `true`: use the JSON endpoints used by `crm_manager-v62.html`:
  - Tickets: `GET task/ticket`
  - Leads: `GET task/lead`
  - Users: `GET users` and `GET task/ticket/agent-profile`, merged by `user_id`.
- CRM Manager read-only list operations reuse these same contracts through CRM.exe process mode: `crm-tickets-list` reads `task/ticket`, and `crm-leads-list` reads `task/lead`. Both resolve active status IDs from `master/task-drop-down`, retain configured date bounds, use offset/limit pagination, deduplicate records, and preserve Ticket follow-up ordering. Runner exposes them at `/api/crm/tickets` and `/api/crm/leads`.
- Calls remain on the existing `task/download-call-log-data` signed-URL report download path; the current source does not define a paginated JSON Calls inventory.
- Runner's Calls tab invokes `crm-calls-report` through CRM.exe process mode. CRM.exe runs the existing `fetch_reports` Calls path, retains the configured date window and signed-URL splitting/download behavior, and returns the generated `call_logs_*.csv` filenames. Runner serves the selected CSV from CRM.exe's configured download directory; CSV contents are omitted from CRM Manager diagnostic logs.

- When `gui=true`, Runner's live CRM manifest reads active status options from `GET master/task-drop-down`. Ticket options are taken only from the `status` group for a ticket/task mode; Lead options are taken from the `status` group for `mode=lead`. Call-log statuses are not exposed as Ticket statuses. Inactive values are omitted and options are sorted by the API `order` field.
- The Runner form displays `--ticket-status` only when Tickets are selected and `--lead-status` only when Leads are selected. The user selects status names; CRM resolves the selected names against the current dropdown response and sends only their corresponding `status_id` values. Direct/legacy GUI-mode CLI invocations that omit a status selection retain the all-active-status behavior.
- GUI-mode ticket and lead requests send offset/limit and configured date boundaries when present. With no branch selection they omit `branch_id` and fetch across all branches. When branches are selected, CRM issues a separate request set per branch, sends that branch's `branch_id`, and merges/deduplicates records across the selected branches. Follow-up Tickets retain the HTML flow's `sort_column=follow_up_date&sort_val=ASC` ordering.
- Pagination follows the API's `data.total` when available, deduplicates records by `id`, and fails explicitly if a reported total cannot be reached or the safety page limit is hit. It does not silently return a partial export.
- Calls and incomplete-reservation operations remain on the existing fetch path in either mode.
- The output retains the Tasker-required ticket fields (`Ticket Id`, `Assignee`, `Ticket Type`, `Ticket Sub-Type`, `Ticket Category`, `Branch`, `Created At`) and lead identifiers (`Lead Id`, `Assignee`). Users output retains `cognito_username` and `UserDepartmentName / Team Name` for Tasker mapping.

## Selection Logic

Based on `ReportType`:

- `All`: fetch all
- `Tickets`: only tickets
- `Calls`: only calls
- `Leads`: only leads
- `Users`: only users
- `None`: return empty object immediately

## Request Metadata

Query parameters:

- `from_date` (can be overridden via CLI `--start-date`). Supports dynamic variables: `today`, `yesterday`, `tomorrow`, `eomonth`.
- `to_date` (can be overridden via CLI `--end-date`). Supports dynamic variables: `today`, `yesterday`, `tomorrow`, `eomonth` (end of month based on start date context if available).
- `email`
- plus report-specific extras

Headers:

- `account_id`
- `app-timezone-plus-minutes`
- `application_id`
- `auth-type: cognito`
- `authorization: Bearer <token>`
- `content-type: application/json`
- `accept: */*`

## Calls Monthly Batching

`split_monthly(from, to)` breaks large call windows into monthly segments before the first request.

Example:

- Input: `2026-01-01` to `2026-03-15`
- Output batches:
  - `2026-01-01`..`2026-01-31`
  - `2026-02-01`..`2026-02-28`
  - `2026-03-01`..`2026-03-15`

## Independent CRM Start Date

The CRM `from_date` configuration field controls the CRM API fetch window (including GUI ticket and lead requests). It is independent of Tasker's per-task `start_date` setting: changing CRM `from_date` changes which records CRM downloads, while changing Tasker `start_date` only filters rows from the downloaded CSV during Tasker processing. CRM GUI CSV write logs include row count and serialized byte size.

## Legacy Direct Fetch logic
When `gui=false`, `users` uses a direct `GET` request via `fetch_users_report` which does not require query parameters (such as `from_date` or `to_date`) and returns the CSV content as a Base64-encoded string instead of returning a signed URL. In `gui=true` mode, Users and Agent Profiles are fetched as paginated JSON and merged.

## Ticket Date Batching

Ticket endpoint requests are initially grouped into batches of at most three calendar months. Partial first and last months retain the requested boundaries. Up to three initial batches run concurrently; failures are collected and reported together, and signed-URL failures can still trigger recursive range splitting. If configured ticket dates cannot be parsed for month batching, the fetcher falls back to one direct request using the original range. Non-ticket endpoint range behavior is unchanged.

## Signed URL Failure Range Splitting

For `tickets`, `calls`, and `leads`, report fetches use `fetch_with_signed_url_split(...)`, which delegates to a concurrent recursive execution strategy (`fetch_recursive`).

Behavior:

1. Try the requested date range first.
2. If the CRM API error text contains `Failed to generate signed url`, split that date range in half.
3. Concurrently retry each half (using `tokio::join!`), recursively splitting again when the same signed-URL error occurs.
4. Stop splitting at a single-day range; if that still fails, return the API error with single-day context.

Each range uses inclusive `from_date` and `to_date` boundaries. Splitting assigns the midpoint to the left range and starts the right range on the following calendar day. Recursive coverage tests verify the original interval is covered exactly once, with no gaps or overlapping days, including odd/even spans, leap-day boundaries, and a multi-month range.

Operational impact:

- Large ticket or lead exports can still be fetched when the backend refuses to sign one oversized CSV.
- Fetch operations that fall back to date splits happen in parallel rather than sequentially, significantly accelerating the extraction of large data sets.
- Call logs are still pre-split monthly, and any failing monthly batch can be split further in parallel.
- A split report returns an array of successful API payloads instead of a single payload.
- Non-signed-URL failures are not retried by this splitter.
- Recent-download suppression for date-ranged reports requires a completion marker for the same date range and all files recorded by that marker to still exist; a lone recent chunk is not proof of completion. Users remain a single direct Base64 payload and retain the recent-file check.
- A completion marker is written only after the fetch and download pipeline succeeds. A failed or partial run cannot create a marker that suppresses the next attempt.

## Concurrency and failure handling

- Up to four top-level report-fetch futures are processed concurrently.
- Recursive date-range splits run concurrently, and signed-URL downloads are processed with up to six downloads in flight.
- The users report's Base64 CSV processing errors are propagated instead of being logged and treated as success.
- The fetcher waits for the download processor to finish before returning a report-fetch error, so queued downloads are not left running detached from the failed request.
- Each signed-URL download is attempted up to three times. If all attempts fail, the fetcher requests a fresh signed URL for the same report range and tries it up to three times; a failed fresh-URL attempt is propagated rather than silently reported as success.
- Download writes use unique temporary files, which are removed on HTTP, stream, write, flush, or rename failures.
- A fetch or download failure causes the overall fetch operation to return an error; it is not represented as a successful report result.

## Result Shape

- Non-call reports stored as direct object values under keys.
- Calls aggregated into a `calls` array.
- Failed tasks contribute `{"error": "..."}` payloads.

## URL Extraction

`extract_urls(results)` scans payloads and arrays for `data.url` and returns `(report_key, url)` tuples for downloader usage.

For performance and memory safety, URL extraction leverages an iterative stack algorithm. The array iteration logic includes a pre-filtering mechanism that skips primitive values (numbers, booleans, strings, nulls) when traversing `Value::Array`, mitigating recursive function overhead and preventing performance regressions or stack overflows when dealing with deeply nested JSON structures or multi-megabyte scalar arrays.

This supports both normal single-payload reports and split reports such as:

```json
{
  "tickets": [
    {"data": {"url": "https://example.com/tickets-part-1.csv"}},
    {"data": {"url": "https://example.com/tickets-part-2.csv"}}
  ]
}
```

## Test Coverage

Unit tests validate:

- monthly split correctness,
- leap-year handling,
- month-end logic,
- recursive date-range halving,
- URL extraction from split report arrays.
- Exact inclusive date coverage across recursive range splits (no missing or repeated dates).

## Performance Optimization

To minimize performance overhead from reference counting when setting up many asynchronous batch tasks, task context variables (`token`, `base_url`, `email`, `account_id`, `application_id`, `tz`) are consolidated into a single `FetchContext` struct, requiring only one `Arc` wrapper to be cloned per spawned task.

## Response-body logging policy

CRM response bodies are not written to logs or embedded in HTTP failure messages because they may contain signed download URLs, report data, or ticket identifiers. Diagnostics retain the endpoint, HTTP status, response size, and redacted headers. The signed-URL range-splitting path retains only the required `failed to generate signed url` marker so its retry behavior remains intact. Bulk incomplete-reservation PATCH logs include the number of ticket IDs, never the IDs or full request body.
