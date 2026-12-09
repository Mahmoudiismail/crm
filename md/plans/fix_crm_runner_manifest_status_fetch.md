# Fix CRM Runner Manifest and Status Selection

## Confirmed findings

- The uploaded `runner.log` shows CRM registered without `plugin_api_version` in the startup snapshots. The log also records HTTP requests to `/api/apps/manifest`, but it does not include the child CRM task log or prove that the manifest request succeeded.
- CRM's GUI manifest requires its own `config.json` to be loaded with `gui: true` before Ticket and Lead status options are returned.
- Runner's manifest endpoint currently starts the executable using the raw registered path, unlike normal app execution which resolves paths relative to Runner's executable directory.
- The manifest endpoint passes the registered `config_path` as-is. CRM resolves relative `--config` paths relative to the CRM executable directory, while Runner's registered paths are relative to Runner's executable directory. This can make CRM load a different/missing config and omit GUI status options.
- Runner's dependency evaluator compares a multi-list argument as one string. A report value such as `tickets,leads` therefore does not satisfy dependencies that allow `tickets` or `leads`.

## Scope

1. Resolve the registered executable using Runner's shared executable-path resolver before invoking `--manifest`.
2. Resolve the registered config path using Runner's executable-directory resolver before passing it to CRM's manifest command. Keep the CRM-specific config argument behavior.
3. Evaluate manifest dependencies against each selected value of a `multi_list` parent argument, while preserving exact matching for scalar arguments.
4. Add regression tests for multi-list dependency matching and document the manifest/config path behavior.
5. Preserve legacy app compatibility and existing task argument persistence.

## Data-fetch verification boundary

The uploaded `runner.log` contains Runner's redacted configuration snapshot and HTTP access lines, not the CRM child process output. It includes an old CRM task error but no associated child log, so the precise data-fetch failure cannot be established from this file alone. This change will make manifest invocation and selected-status propagation deterministic; it will not claim the API fetch itself is verified until a CRM task log or runtime test is available.

## Verification

- Run formatting and focused Runner tests for manifest dependency evaluation.
- Run CRM and Runner package tests/builds where the available environment permits.
- Review the complete diff and CI results before declaring completion.
