# Yasweb Clippy unused-mut repair

## Scope
Fix the two `unused_mut` errors reported by the Clippy job for PR #507.

## Implementation
- Remove `mut` from the local `columns` binding created from the API response.
- Remove `mut` from the local `columns` binding used by XLSX export.
- Retain the `persist_discovered_filters` compatibility wrapper because existing-report discovery paths and regression tests still call it; it delegates to `persist_discovered_report` without changing existing report types.
- Preserve the existing server-provided column order; do not introduce sorting or mutate column metadata.

## Verification
- Run `cargo fmt --all -- --check`.
- Run `cargo clippy -p yasweb --all-targets --all-features --locked -- -D warnings`.
- Run `cargo test -p yasweb --all-features --locked`.
- Re-run Clippy to confirm the compatibility wrapper is used and no dead-code warning remains.
- Confirm the latest PR workflow results before treating the repair as complete.

## Risk
This is a mutability-only cleanup. It must not change report payloads, exported columns, or column ordering.
