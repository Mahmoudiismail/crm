# Yasweb Unified Filter Settings Plan

## Scope
- Close the diagnostic-log-only PR without merging; implement this work on a new branch based on `main`.
- Do not change Diagnostic Recorder redaction or logging behavior.
- Add per-report, per-filter settings while retaining the existing filter value and option-cache structures.
- Apply the same configured filter values, defaults, and mandatory validation before either API or Browser execution.
- Preserve and extend per-report filter option caching for both engines.
- Migrate legacy configurations safely on first startup without discarding existing values or options.
- Update Yasweb operational documentation and add regression tests.

## Configuration model
- Keep `ReportConfig.filters` as the current-value map for compatibility.
- Add a separate `filter_settings` map keyed by filter name. Each setting contains nullable `mandatory: bool` and optional `default: string`.
- An unset `mandatory` preserves API metadata behavior and is optional in the Browser preflight; explicit `true`/`false` overrides that behavior.
- Legacy date keys migrate to explicit `mandatory = true`; other legacy filters migrate with `mandatory = None`.
- During startup migration, ensure every existing filter has a settings entry and persist the migrated configuration atomically only when changed.
- Preserve report type, current values, cached options, date-key settings, download paths, and unknown report-level fields supported by the current serde model.

## Runtime behavior
- Resolve values per selected report: explicit CLI/runtime value wins; otherwise use a non-empty configured current value; otherwise use the setting's non-empty default.
- Validate all mandatory filters before starting API login/report requests or launching Chrome. Empty/whitespace values do not satisfy mandatory validation.
- Optional filters may remain empty.
- Keep date CLI mapping and date-format behavior intact; date keys are included in the same mandatory validation path when represented as report filters/settings.
- API metadata may supply filter names/options; Browser discovery continues to supply visible filter names/options. Persist discoveries into the selected report only, without overwriting user values/settings.
- API-only metadata absence for config-only filters must not bypass common validation or cause browser/API behavior to diverge.

## Verification
- Unit tests for legacy config migration and idempotence.
- Unit tests for explicit value, configured value, default, mandatory missing, and optional empty cases.
- Tests proving the same resolver/validator is used independent of selected engine.
- Persistence tests proving options remain isolated per report and existing values/settings are retained.
- Run formatting, Yasweb tests, workspace checks/Clippy as available; inspect the final diff and CI status. Do not claim checks passed unless actually run.
