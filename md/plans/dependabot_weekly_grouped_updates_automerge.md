# Weekly Dependabot Updates and Test-Gated Auto-Merge

## Goal
Configure Dependabot to check the Rust workspace weekly on Sunday and group all Cargo dependency updates into one version-update PR. Automatically squash-merge only Dependabot PRs after the complete `Test` workflow succeeds.

## Scope
- Add `.github/dependabot.yml` for the Cargo workspace root (`/`).
- Schedule checks for Sunday at 02:00 in `Africa/Cairo`.
- Group all Cargo version updates into one group and all Cargo security updates into a separate group.
- Set Dependabot's supported open-PR limit to 100; Dependabot does not support a literally unlimited value.
- Add a `workflow_run` workflow that waits for the existing `Test` workflow to complete successfully before merging.
- Extend `Test` path filters so changes to the Dependabot config and auto-merge workflow run the full affected-package validation.
- Document configuration, limitations, and safety gates in `md/DEPENDABOT.md`.

## Auto-merge safety invariants
1. Only react to completed runs of the workflow named `Test`; the matching PR must target `main`.
2. Require the workflow conclusion to be `success`.
3. Require a matching open PR authored by `dependabot[bot]`.
4. Require the PR to target `main`, originate from this repository, and have a head SHA exactly matching the tested workflow run.
5. Merge with squash; if GitHub branch protection or repository policy blocks the merge, leave the PR open.
6. Never merge human-authored PRs or a newer commit that was not covered by the successful run.

## Verification
- Inspect the created YAML and documentation on the feature branch.
- Confirm the workflow name and trigger match `.github/workflows/test.yml` and that Dependabot automation changes trigger it.
- Confirm Dependabot's Cargo directory is the workspace root.
- Confirm the PR diff contains only the intended configuration, workflow, plan, and documentation.
- CI and a live Dependabot run must be observed after merge; neither can be claimed in advance.

## Known platform limitation
Dependabot's `open-pull-requests-limit` has a maximum supported value of 100; it cannot be configured as unlimited. Grouping is per ecosystem, so future additional ecosystems would have separate grouped PRs.
