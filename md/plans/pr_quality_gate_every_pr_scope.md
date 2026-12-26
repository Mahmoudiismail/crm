# PR Quality Gate — Scope Decision

## User decision
The user explicitly confirmed that the required PR Quality Gate must run for **every pull request targeting `main`**, including Markdown-only, documentation-only, and configuration-only changes.

## Implementation
- Remove `pull_request.paths` filtering so GitHub creates a check run for every PR targeting `main`.
- Keep the existing `push.paths` filter for main-branch CI efficiency; the every-PR requirement applies to PR events.
- Preserve change detection so language-specific and package-specific work can be skipped when irrelevant.
- Add one stable aggregate job named **PR Quality Gate**. It must always run, require package detection and formatting to succeed, fail when any applicable validation fails or is cancelled, and accept a conditional job as skipped only when its change detector says that validation is not applicable.
- Configure **PR Quality Gate** as a required status check in repository rules/branch protection after the workflow is available on the default branch. This administrative setting cannot be confirmed or changed with the current GitHub integration permissions.

## Existing workflow behavior retained
- Existing formatter behavior and its write permission are not being classified as a security finding based solely on the presence of write permission. Any future change to formatter behavior requires a separate demonstrated correctness or security reason.
- The quality gate is not an AI semantic code review. It is a deterministic CI gate for formatting, affected package checks, script validation, and dependency policy.

## Verification requirements
- Verify workflow syntax and expression validity.
- Exercise at least: documentation-only PR, Rust-only PR, JavaScript-only PR, PowerShell-only PR, dependency-manifest PR, shared-root-code PR, and a deliberately failing applicable check.
- Confirm that every case produces the same final check name and that failures propagate to **PR Quality Gate**.
- Do not claim the check is required for merge until a repository administrator configures it and verifies the ruleset.
