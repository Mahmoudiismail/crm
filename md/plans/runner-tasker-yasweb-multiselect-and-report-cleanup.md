# CRM Runner, Tasker, and Yasweb Fixes

## Scope

Implement the complete approved request in one pull request:

1. Remove genuinely unused direct dependencies from Runner and Tasker after auditing production and test-only references.
2. Fix Yasweb API temporary-directory lifecycle so per-run temporary data is cleaned after success and failure without deleting another process's files or persistent user data.
3. Extend Runner's Branch List UI to support selecting multiple branches, Select All, and Clear All; pass the selected branches to Tasker while preserving the existing single-branch and filter behavior.
4. Remove the specified internal columns from final TKT and Lead report outputs only, retaining source fields needed for filtering or processing.

## Dependency audit

- Search all Runner sources, integration tests, and build scripts for `reqwest`. If it is only needed by GUI integration tests, move it to `[dev-dependencies]` rather than removing the crate entirely; if it is unused in all Runner targets, remove it.
- Search Tasker sources and tests for the Rust `regex` crate. If only tests use it, move it to `[dev-dependencies]`; remove it only if no target uses it.
- Regenerate/update Cargo.lock using the workspace's supported Cargo workflow.

## Yasweb temporary cleanup

- Trace the API run's temporary directory creation, every file written beneath it, and all success/error return paths.
- Use a unique per-invocation directory rather than shared fixed names where cleanup could race with concurrent runs.
- Ensure cleanup is attempted on both success and failure using a scoped cleanup guard or equivalent lifecycle-safe mechanism.
- Do not remove shared OS temp roots, persistent downloads, diagnostics, logs, or files owned by another process.
- Add behavioral tests proving the invocation-owned temporary directory is removed after success and failure and that unrelated/concurrent invocation data remains intact.

## Runner multi-select Branch List

- Trace the Branch List control, its persisted task configuration/serialization, CLI argument generation, and Tasker branch filtering.
- Support zero, one, or many selected branches, plus Select All and Clear All actions.
- Preserve compatibility with existing single-branch saved configurations and existing filters.
- Ensure all selected branches are passed to Tasker without ambiguous delimiter parsing; prefer the existing repeated-argument or structured serialization convention if available.
- Add tests for zero, one, and multiple branches, legacy single-branch config loading, Select All/Clear All state, and filter compatibility.

## Final report columns

- TKT outputs must omit: `Ticket Id`, `Assignee`, `Due Date`, `SLA TAT`, `Follow Up`.
- Lead outputs must omit: `Lead Id`, `Assignee`, `Updated At`, `Follow Up`.
- Apply to final report exports (CSV, Excel, HTML/email) where those outputs are produced.
- Retain the fields in raw input/internal data where required for joins, filtering, deduplication, or processing.
- Add output-level regression tests that assert these headers are absent and verify retained operational columns/data remain correct.

## Documentation

- Update the relevant operational documentation under `md/` in the same PR, in accordance with `md/AI_DOC_POLICY.md`.
- Keep this plan in `md/plans/` and commit it with the implementation.

## Verification

- Run focused tests for Yasweb cleanup, Runner selection/argument flow, and Tasker report output.
- Run formatting, Clippy, and workspace tests (or the repository's documented CI-equivalent commands).
- Review the complete diff against this plan and the original request.
- Do not claim any check passed unless it was actually executed. If the available environment cannot execute Windows-specific behavior, rely on CI for that portion and report the limitation.

## Delivery

- Use this single branch and create one PR targeting `main`. Do not modify `main` directly or create parallel PRs.
