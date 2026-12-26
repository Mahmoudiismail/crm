# PR Quality Gate — Project-Affecting Changes Only

## User decision
The user clarified that the PR Quality Gate must **not** run for every PR. It should run only when a PR changes files that can affect the shipped application, its build, runtime behavior, embedded scripts, dependency policy, or validation tooling.

Documentation-only changes, Markdown files, GitHub Actions workflow YAML files, editor metadata, devcontainer metadata, and unrelated repository metadata must not trigger the workflow.

## Trigger policy implemented on the review branch

The `pull_request` and `push` path filters include:
- Rust source and tests: `**/*.rs`
- Application JavaScript and PowerShell assets: `**/*.js`, `**/*.ps1`
- Application JSON/JSONC configuration and data: `**/*.json`, `**/*.jsonc`
- TOML manifests/build configuration and dependency policy: `**/*.toml` (including Cargo manifests and `deny.toml`)
- Cargo lockfiles: `Cargo.lock`, `**/Cargo.lock`
- CI helper scripts that determine affected packages: `.github/scripts/**`
- Docker build context exclusions: `.dockerignore`
- The shipped Tasker config example: `tasker_config.json.example`

Explicit exclusions:
- Markdown/documentation files, including `md/**` and `AGENTS.md`
- All GitHub Actions workflow YAML files and other YAML automation metadata
- `.vscode/**` and `.devcontainer/**`
- `.gitignore`, licenses, and other metadata that does not affect the shipped application or its validation

The filter intentionally includes JS/PS application assets because they are embedded in binaries at build time through `include_str!`/ScriptManager. A script-only app change must run the owning Rust package's Clippy, tests, and release build in addition to the script syntax validator.

## Quality Gate behavior
- The stable aggregate job name remains **PR Quality Gate** for every workflow run that passes the path filter.
- The aggregate job must run after all applicable checks, fail if any applicable check fails or is cancelled, and accept a conditional check as skipped only when the change detector marks it inapplicable.
- Documentation-only and workflow-YAML-only PRs intentionally produce no run of this workflow.
- The gate is deterministic CI validation; it is not an AI semantic code review.

## Verification matrix
1. Markdown-only PR: no workflow run.
2. Workflow YAML-only PR: no workflow run.
3. VS Code/devcontainer metadata-only PR: no workflow run.
4. Rust-only PR: affected package formatting, Clippy, tests, and release build.
5. JavaScript-only app PR: owning package Clippy, tests, release build, and JS validation.
6. PowerShell-only app PR: owning package Clippy, tests, release build, and PowerShell validation.
7. JSON/JSONC app config or TOML/Cargo dependency PR: affected package checks and dependency policy checks where applicable.
8. `.github/scripts/**` change: shared package checks plus detector tests.
9. Deliberately failing applicable check: **PR Quality Gate** fails.
10. Fork-originated PR: checkout and validation use the fork head.

## Current known defect
The current detector explicitly skips `.js` and `.ps1` when selecting affected Rust packages. As a result, script syntax checks run but the owning application build/test matrix is skipped for script-only changes. This is recorded as CI-008 and must be corrected before the gate is considered complete.

## Repository constraints
- Continue on `audit/full-code-review-pr-quality-gate`.
- PR #555 is currently open. Respect the one-open-PR preference; do not open a second PR until #555 is closed or merged.
- Do not merge automatically.
- The repository ruleset/branch-protection required-check setting still needs an administrator after the workflow is merged.
- Do not claim CI verification passed until an Actions run is observed.
