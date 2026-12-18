# Repository-Wide Log Build Commit Metadata

## Objective

Make every application-owned diagnostic log attributable to the exact Git commit embedded in the executable or script that produced it. Use the full build commit SHA as the primary code identity. Do not introduce application/package version fields.

## Scope

Executables in the Cargo workspace:
- Runner (`apps/runner`)
- CRM (`apps/crm`)
- Tasker (`apps/tasker`)
- Yasweb (`apps/yasweb`)
- CRM Updater (`apps/crm_updater`)
- WXCC Handler (`apps/wxcc_handler`)

CRM Manager is part of Runner and therefore uses Runner's process identity.

Audit all log producers, including:
- Shared `tracing` setup in `src/utils.rs`
- Runner's standalone `TaskLogger` and per-task logs
- Managed PowerShell and JavaScript scripts installed through `ScriptManager`
- CRM Updater's detached `apply_update.ps1` log
- Yasweb diagnostics scripts and browser/network diagnostics
- Child-process stdout/stderr capture and any other direct file writers found in a repository-wide audit

## Build identity

1. Produce one consistent compile-time metadata contract for all workspace packages.
2. Embed the full Git commit SHA (not a 12-character abbreviation) in every executable.
3. Prefer the checked-out Git `HEAD` SHA, validating that it is a full hexadecimal commit identifier. This is authoritative for the source actually compiled; pull-request workflows may expose a synthetic merge commit through `GITHUB_SHA` while explicitly checking out the PR head. Use a validated full `GITHUB_SHA` only as a fallback when Git metadata is unavailable.
4. Fail the build with an actionable error when no trustworthy commit SHA is available. Never silently emit `unknown`, an empty value, or a truncated value.
5. Embed UTC build timestamp, Cargo build profile, target triple, and a dirty-worktree indicator where these can be determined reliably. Document the semantics and limitations of the dirty indicator.
6. Ensure package-local build scripts cannot overwrite or omit fields from the shared contract. In particular, remove the current divergence between root `build.rs` and `apps/runner/build.rs`.
7. Add correct Cargo rerun directives for relevant Git metadata and environment inputs.

## Runtime log metadata

Create a shared provider in `crm_tool` for application identity and per-process session metadata. Each process must have:
- stable application/executable name
- its own full build commit SHA
- build timestamp/profile/target/dirty state
- PID
- a unique session ID generated once per process
- UTC log/session start timestamp

Emit an unambiguous session-start metadata header to each application-owned log stream/file when that session begins. Preserve existing append/rotation behavior and historical log content. Do not rewrite old logs. Ensure ordinary tracing events remain attributable to the same session; use structured fields or an equivalent consistent event context where feasible.

Avoid logging credentials, tokens, authorization headers, customer data, or command arguments merely to populate metadata.

## Application-specific integration

### Shared tracing applications
Integrate the provider into CRM, Tasker, Yasweb, WXCC Handler, and CRM Updater through the shared logging initialization path. Confirm each app supplies a stable app name and that all configured file outputs receive the session header.

### Runner
Integrate both the top-level Runner tracing log and the independent `TaskLogger`. Task logs must identify Runner as the log producer and separately record the target executable/application and task identity. Do not mislabel a child executable's own log as Runner.

### Child processes and scripts
Keep process identities separate. A child executable must report its own compile-time build metadata and generate its own session ID. Parent task logs may record the child executable name/path and process lifecycle, but must not claim the parent's build commit is the child's build commit.

For managed scripts, add safe provenance fields identifying the owning application, script filename, and parent process/session. Where a script creates a standalone log, write a metadata header before task events. Use the owning executable's build identity only as provenance, clearly labeled as the host build; do not represent a script as independently compiled.

### CRM Updater detached update script
Extend the detached update log header with updater host build commit, script identity, parent/child PID, and a unique script-session identifier. Record current and target executable commit metadata when available. Verify the post-update executable's embedded commit by querying the new executable or a reliable embedded-metadata mechanism; do not infer success solely from file replacement.

## Compatibility and failure behavior

- Existing logs without metadata remain readable and unchanged.
- New sessions append a new clearly delimited header to existing files.
- Metadata generation failures must be explicit and must not silently substitute misleading placeholders.
- Keep current log levels, destinations, rotation, and diagnostic detail unless a narrowly necessary change is documented.
- Do not expose secrets or increase sensitive-data logging.

## Tests and acceptance criteria

1. Build metadata parsing rejects short, malformed, non-hex, or missing commit values.
2. Full commit SHA is embedded consistently in all six workspace executables.
3. Each process creates one session ID and repeated metadata access within that process returns the same ID.
4. Separate process starts receive distinct session IDs.
5. Metadata headers are emitted to each supported file logging path, including Runner's TaskLogger and updater detached logging.
6. Runner task logs distinguish Runner host identity from target executable identity.
7. Script logs clearly identify host provenance without falsely claiming a script has an independent binary commit.
8. Existing log content is preserved and remains parseable.
9. Tests verify behavior, not only source-text presence.
10. No credentials or tokens appear in metadata.
11. Run focused Rust tests and workspace verification after implementation. GitHub Actions remains the final CI gate; do not claim CI success before it runs.

## Documentation

Update the relevant files under `md/`, including architecture, operations, Runner, and CRM Updater documentation. Explain the metadata schema, commit provenance rules, session behavior, compatibility with old logs, and how to use commit SHA to correlate logs with source history.

## Delivery

Use one feature branch and one pull request against `main`. Commit the plan in `md/plans/` alongside implementation. Keep commits incremental by distinct fix. Do not modify `main` directly.