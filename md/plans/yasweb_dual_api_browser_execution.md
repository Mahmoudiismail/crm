# Yasweb Dual Browser/API Execution Mode

## Goal

Add a selectable API execution engine to Yasweb while preserving the existing browser/iframe engine unchanged. The existing yasweb_config.json gets a top-level Api boolean:

- "Api": true: execute report requests through the Yasweb MIS API and generate XLSX files locally from returned data.
- "Api": false or a missing field: use the existing Chrome/iframe automation path.

Both engines remain behind the existing Yasweb CLI and Runner manifest contract. The API engine must not launch Chrome.

## Confirmed HAR contract

The supplied HAR contains a successful MIS report execution sequence on the MIS service:

- GET /api/v1/MISManager/GetInitialData
- POST /api/v1/MISManager/GetMISReportList
- POST /api/v1/MISManager/GetSearchFilters
- POST /api/v1/MISManager/GetAssociatedMisReportList
- POST /api/v1/MISManager/GetreportColumns
- POST /api/v1/MISManager/GetReportData

The MIS service is exposed on port 8078 in the captured deployment. Authentication calls are made against port 8036. The captured portal's client configuration supplies tenant ID via x-tenant-id; the MIS requests in the HAR contain that header and no Cookie or Authorization header. The login request is encrypted as AES-CBC/PKCS7 by the web client; the HAR response contains tokenData with access/refresh token metadata. API behavior must be implemented from observed request/response contracts and must not log credentials, tokens, patient data, or complete request/response bodies.

The GetReportData response contains data.reportData, data.reportColumns, and data.validationResponse. The captured execution returned rows while excelFile was null, so the application must generate the XLSX itself.

## Configuration and compatibility

- Add api: bool with serde rename Api to YaswebConfig.
- Default is false, preserving every existing config and the current browser behavior.
- Do not change or remove browser modules.
- Keep report scheduling, date-variable substitution, report concurrency limit, output path precedence, filename sanitization, and CLI flags shared.
- The API path is selected before any Chrome profile or Browser is created.
- No automatic fallback between engines: an API failure is reported as an API failure.

## API engine

Create an isolated yasweb::api module containing:
- URL/config derivation from the configured portal URL with optional explicit API endpoint overrides only if required by deployment variation.
- Login/site selection using the employee ID and credentials already in Yasweb config; select the unique default site from the Sites response and fail clearly if the response has no unique default.
- AES-CBC/PKCS7 request-body encryption for the observed SignIn contract.
- HTTP client with bounded request timeout and safe response parsing.
- MIS report discovery and lookup by configured report name; reject ambiguous or missing matches rather than selecting an arbitrary report.
- Filter metadata discovery, parameter validation/mapping, report-column discovery, and report execution.
- Detect authentication/authorization expiry responses and perform one serialized re-login per API client session; do not allow parallel reports to stampede the login endpoint.
- Return a normalized report result with column metadata and rows, without exposing API-specific response types to the shared output path.

If the API's report endpoint does not actually require an Authorization header (as the HAR indicates), do not invent one. Keep the login-derived employee, user, hospital, and site identifiers required by the observed request bodies. Document the observed auth boundary.

## XLSX output

Generate an XLSX workbook locally from reportData and reportColumns:
- Preserve server-provided column order and display labels.
- Preserve empty values and avoid converting identifiers or leading-zero values into numbers.
- Write row values safely for JSON scalar and null values; handle nested values deterministically.
- Use unique output naming with the existing date/time suffix behavior and output directory precedence.
- Write to a temporary file then atomically finalize it to avoid exposing partial workbooks.
- Reuse the existing finalize_download path only if it can safely accept an already-generated file without depending on browser temp directories; otherwise extract a shared safe finalization helper.

## Shared orchestration

- Keep current filter/date preparation and CLI behavior.
- API and browser modes share the same report task orchestration, semaphore, output naming, and error aggregation.
- API mode must not create Chrome profiles, launch Chrome, or create browser download temp directories.
- Filter discovery should continue to populate the existing report filter cache where the API response provides reliable labels/options.
- Keep existing save_html_diagnostics, headless, and keep_open behavior scoped to Browser mode.

## Tests and verification

Add unit/behavioral tests for:
- Config defaults to Browser mode when Api is missing and correctly parses both values.
- URL derivation and API endpoint construction.
- AES-CBC/PKCS7 payload encoding against a deterministic known vector.
- Default-site selection, including missing and ambiguous default-site failures.
- Report-name matching and ambiguous/missing report failures.
- API response envelope and validation error handling.
- XLSX headers, column order, row values, nulls, and leading-zero preservation (read back with calamine).
- Output filename collision handling and date/time suffix behavior.
- Shared concurrency limit and no browser launch in API mode where testable.
- Browser mode remains behaviorally unchanged.

Run formatting, Yasweb tests, workspace checks/tests as feasible, and inspect CI results. Do not claim a check passed unless it actually ran.

## Documentation

Update md/CONFIG.md, md/ARCHITECTURE.md, and md/YASWEB_DEV.md to document the new mode, default, API behavior, local XLSX generation, concurrency, authentication handling, and troubleshooting. Keep this plan in the same change set.
