# Full Repository Code Review and PR Quality Gate

## Status
- Planning branch created from `main` at `95a12932a2ef65e1cc3b92ec9ee075570fa3f31a`.
- This document records the approved scope and execution sequence.
- No production-code or workflow changes are included in this planning commit.
- Audit findings are not considered confirmed until the current implementation and call paths are inspected.

## Objectives
1. Perform an evidence-based review of the complete current repository, not only the latest PR diff.
2. Verify correctness, security, reliability, performance, maintainability, Rust idioms, and practical SOLID/DRY alignment.
3. Separate confirmed defects from historical findings, design preferences, and unverified risks.
4. Produce a traceable report with severity, evidence, impact, reproduction scenario, smallest safe remediation, and regression-test strategy.
5. Design and implement a deterministic GitHub Actions PR quality gate that reports one stable required check and blocks merging when mandatory checks fail.
6. Preserve application behavior, Windows support, release semantics, existing interfaces, and the repository's one-branch/one-PR workflow.

## Repository constraints
- Follow `AGENTS.md` and the complete original user request.
- Work on this single branch and produce one PR; do not commit directly to `main`.
- Keep changes minimal and evidence-driven. No speculative rewrites, abstractions, or file splits.
- Do not use local/Jules tests as a substitute for repository CI; report exactly which checks were actually run and their outcomes.
- Use the existing affected-package detection where it is correct, and ensure shared-library/root/config changes trigger all dependent checks.
- Keep CI least-privilege, avoid write permissions for validation jobs, pin action versions consistently with repository policy, and prevent untrusted PR code from receiving secrets or write tokens.
- Preserve the Windows target for application-specific build/test behavior.

## Phase 1 — Baseline and repository inventory
1. Re-read `AGENTS.md`, workspace/package manifests, lockfile, architecture and operational documentation, CI workflows, scripts, dependency policy, and prior audit plans.
2. Enumerate all tracked source, tests, scripts, manifests, configuration, and workflow files.
3. Identify actual Cargo package/workspace relationships and binary boundaries.
4. Record current branch/main SHA, open PRs, workflow status, and existing CI behavior.
5. Inspect existing workflows end-to-end, including all jobs, conditions, permissions, cache keys, path filters, concurrency, artifacts, and failure propagation.

## Phase 2 — Full production-code review
Review every production module across:
- Runner
- CRM
- Tasker
- YASWEB
- WxCC Handler
- CRM Updater
- Shared/root crate and utilities

For each module inspect:
- Error propagation, false-success paths, panic/unwrap/expect reachability, and actionable context.
- Ownership, borrowing, lifetimes, unnecessary clones/allocations, and API boundaries.
- Async correctness: blocking work on runtime threads, lock scope, cancellation, task supervision, bounded concurrency, and shutdown.
- HTTP behavior: authentication, token refresh, status handling, timeouts, retries, idempotency, pagination consistency, response-size limits, rate limits, and URL/secret redaction.
- Persistence: atomic writes, cross-process coordination, corruption recovery, path validation, temporary-file cleanup, and concurrent read-modify-write.
- Process lifecycle: executable identity, arguments, working directory, process-tree termination, timeouts, restart/rollback, and exit-code handling.
- Data integrity: CSV/JSON parsing, headers, duplicate handling, schema evolution, filtering, sorting, exports, and partial-result behavior.
- Windows-specific APIs, PowerShell invocation, COM automation, browser automation, and filesystem semantics.
- Logging/diagnostics: PII/secret exposure, cardinality, usefulness, and failure behavior.
- Resource use: unbounded queues, response buffering, concurrency, handles, child processes, and large-file processing.

Findings must cite exact current paths/functions and explain a realistic trigger. Historical audit statements must be revalidated; stale or disproven claims must be explicitly closed rather than repeated.

## Phase 3 — Architecture, SOLID, and DRY review
- Evaluate SRP and module/function cohesion where it affects correctness or change risk.
- Evaluate dependency direction and test seams; add abstractions only when a concrete use case justifies them.
- Compare repeated parsing, normalization, retry, logging, process, and persistence logic. Share only logic with identical semantics.
- Check public/internal API boundaries and configuration compatibility.
- Review large or highly coupled modules for concrete change hazards; file length alone is not a defect.
- Review Rust best practices and Clippy policy without treating stylistic preferences as correctness defects.

## Phase 4 — Tests and dependency posture
- Map tests to production invariants and identify untested critical failure modes.
- Distinguish source-text assertions from behavioral tests; prioritize runtime tests for concurrency, persistence, process lifecycle, rollback, and security boundaries.
- Inspect dependency freshness, advisory exceptions, duplicate versions, licenses, unused dependencies, and reproducibility.
- Verify Cargo.lock policy and locked builds.
- Do not claim tests pass unless a real CI result confirms them.

## Phase 5 — Findings report and remediation plan
Create/update a comprehensive audit report under `md/audits/` with:
- Executive summary and reviewed commit.
- Findings grouped by P0/P1/P2/P3 (or explicitly deferred).
- Exact evidence and affected code paths.
- Trigger/reproduction conditions and user/business impact.
- Confidence and whether the finding is confirmed, suspected, or historical/closed.
- Smallest safe remediation and required behavioral regression tests.
- Cross-cutting patterns, architecture observations, and prioritized follow-ups.
- Explicit limitations where external systems or real Windows integrations cannot be exercised in CI.

Severity:
- P0: exploitable security exposure, material data loss/corruption, or critical false-success behavior.
- P1: reproducible functional/reliability defects, unsafe races, or important resource/process lifecycle failures.
- P2: meaningful maintainability, performance, or testability problems with bounded impact.
- P3: low-risk cleanup/documentation improvements.
- Deferred: speculative redesign or changes without demonstrated benefit.

## Phase 6 — PR Quality Gate design and implementation
Design the PR workflow around a single stable final gate:
1. Trigger for every PR targeting `main`, including documentation/configuration/workflow-only changes. Avoid path filters that can leave a required check permanently pending or skipped.
2. Run a deterministic format check (`cargo fmt --all -- --check`) without modifying or pushing commits to the PR branch.
3. Validate JavaScript syntax and relevant Node tests when applicable.
4. Parse/validate PowerShell scripts on Windows when applicable.
5. Detect affected Cargo packages correctly, including root/shared code, workspace manifests, lockfile, build scripts, and workflow/script changes.
6. Run affected-package Clippy with warnings denied and affected-package tests/builds using `--locked`; run full workspace checks when dependency/shared changes require it.
7. Run dependency/security policy checks (advisories, licenses, bans) with explicit documented exceptions.
8. Ensure every conditional job has a deterministic outcome and the final gate fails on any required failure or skipped mandatory check.
9. Use least-privilege permissions, safe checkout behavior, concurrency cancellation, and cache keys that are reusable across PRs but cannot let untrusted PRs poison trusted builds.
10. Keep the workflow maintainable and avoid unnecessary parallel Windows runners if a sequential job materially improves cache reuse and cost.
11. Document the exact required status-check name and the repository settings that an administrator must enable.

The workflow must not pretend to perform semantic AI code review. Automated static analysis and tests complement, but do not replace, human review.

## Phase 7 — Verification and final review
1. Review the complete implementation diff against this plan and the original user request.
2. Run relevant workflow/script validation and tests where supported; rely on observed GitHub Actions results for authoritative CI status.
3. Fix failures, rerun affected checks, and rerun the full required verification after final changes.
4. Confirm the final PR includes the audit report, approved fixes (if any), workflow, and documentation.
5. Do not merge unless explicitly requested and all required checks are green.
6. Report remaining limitations, external/manual setup required, and any unresolved findings.

## Initial observations (not final findings)
- The existing `.github/workflows/test.yml` currently has a format job that runs `cargo fmt` and may commit/push formatting changes to same-repository PR branches; the proposed PR gate should be check-only.
- The existing test workflow uses path filters. Their completeness and their effect on required-check behavior need verification.
- The existing dependency workflow/check invocation needs inspection to confirm whether advisories, licenses, and bans are all enforced.
- `deny.toml` currently contains advisory ignores and license/bans configuration; each exception must be reviewed for justification and expiry.
- The current `main` head at planning time is `95a12932a2ef65e1cc3b92ec9ee075570fa3f31a`. PR #555 is separate and was open with CI in progress at the time of initial inspection; it is not silently included in this baseline.

## Planning decision requiring user clarification
- The current root `AGENTS.md` contains a repository memory stating that `test.yml` should trigger on PRs only when Rust source, `Cargo.toml`, or `Cargo.lock` changes.
- The user's current request asks for a review before every PR is merged. These scopes differ for documentation-only and other non-code PRs.
- Do not silently override either instruction. Keep the trigger-scope decision open until the user confirms whether the required gate must run for every PR (including docs-only) or only code/dependency PRs.
- Only one PR is currently open (#555). Respect the repository's one-open-PR preference; do not open a second PR until #555 is closed/merged. Continue the audit branch without creating another PR.
