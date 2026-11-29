# Dependabot

## Weekly Rust dependency updates

Dependabot monitors the Cargo workspace from the repository root (`/`) and checks for updates every Sunday at **02:00 Africa/Cairo**.

All Cargo version updates are grouped into one version-update PR. Cargo security updates are grouped separately so security remediation is not held behind the weekly version-update schedule.

Dependabot's `open-pull-requests-limit` is set to **100**, the maximum supported value. Dependabot does not provide a literal unlimited setting. Grouping is per package ecosystem; if another ecosystem is added later, it will have its own grouped PR.

## Automatic merge policy

The `Dependabot Auto-Merge` workflow listens for completion of the repository's `Test` workflow. It merges only when all of these conditions hold:

- The completed workflow is `Test` and its conclusion is `success`.
- The run was triggered by a pull request targeting `main`.
- The PR is open, is not a draft, and was authored by `dependabot[bot]`.
- The PR comes from this same repository and targets `main`.
- The PR head SHA exactly matches the commit tested by that successful workflow run.

Eligible PRs are squash-merged. If GitHub branch protection, required reviews, or repository permissions prevent the merge, the workflow fails and leaves the PR open. Human-authored PRs are never eligible.

The workflow deliberately does not merge based on a partial job result or on a successful run for an older PR commit.

## Files

- `.github/dependabot.yml`: update schedule, Cargo grouping, and PR limit.
- `.github/workflows/dependabot-automerge.yml`: Test-gated merge automation.
- `.github/workflows/test.yml`: the existing validation workflow; its name is `Test`. Its path filters include both Dependabot configuration files so changes to this automation are validated by the same workflow.

## Operational verification

After this configuration is merged, verify the first scheduled Dependabot run and its generated PR. Confirm that the `Test` workflow completes successfully and that the auto-merge workflow merges only the matching Dependabot commit. A successful configuration PR CI run alone does not prove that the scheduled Dependabot or auto-merge lifecycle has run.
