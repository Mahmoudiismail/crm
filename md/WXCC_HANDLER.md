# WXCC Handler

## Purpose and constraints

WXCC Handler is a Windows-only, command-based process application in the CRM Rust repository. It is Rust-first and may invoke package-owned PowerShell scripts for Windows-specific operations when required.

- Use documented Cisco Webex / Webex Contact Center APIs only.
- Do not use browser automation, undocumented endpoints, or UI scraping.
- Keep the implementation process-based; Runner launches it as an independent executable.
- OAuth credentials and tokens are stored in local JSON for V1. DPAPI is intentionally not used.
- Never print client secrets, access tokens, refresh tokens, or authorization codes in logs.

## Phase 1: process and OAuth foundation

The package produces wxcc_handler.exe and exposes a Runner-compatible --manifest.

Default configuration is wxcc_config.json beside the executable. Override it with --config PATH; relative paths resolve beside the executable.

Initialize the file with:

```powershell
wxcc_handler.exe config init
```

Set these values in wxcc_config.json:

- client_id: Webex Integration client ID.
- client_secret: Webex Integration client secret.
- redirect_uri: Exact URI registered for the Integration. The handler derives the callback scheme, port, host, and path from this value; only `localhost` and `127.0.0.1` are accepted.
- callback_tls_cert_path and callback_tls_key_path: PEM certificate chain and private key paths, required together only when `redirect_uri` uses `https://`. Relative paths resolve from the configuration file directory. The certificate must be trusted by the browser and valid for the configured loopback hostname.
- scopes: Array of approved Webex Contact Center OAuth scopes required by enabled operations. Data Collection requires `cjp:config_read`.
- org_id: Webex Contact Center organization ID.
- api_base_url: Regional Webex Contact Center API base URL (for example, `https://api.wxcc-us1.cisco.com` for US1; use the base URL for your tenant's actual region).
- access_token, refresh_token, access_token_expires_at, refresh_token_expires_at: Managed by the application.
- pending_oauth_state: Temporary OAuth state for callback validation.
- log_stdout_level and log_file_level: Independent tracing levels.

V1 stores client secret and tokens in plain local JSON by explicit project decision. Protect the file using Windows account and filesystem permissions. Never commit a populated config.

## Runner integration

WXCC Handler is registered in Runner as a normal process application. The Runner Apps page detects `wxcc_handler.exe` and exposes a dedicated **Login** button. This is an interactive app-management action, not a scheduled task action: Runner starts `wxcc_handler.exe auth login`, the handler opens the default browser, receives the localhost OAuth callback, validates OAuth state, exchanges the authorization code, and saves tokens locally.

Reports and data exports remain ordinary Runner tasks. The process manifest exposes only non-interactive actions:

- `config-init`
- `config-check`
- `data-collect`

Example Runner task arguments:

```powershell
wxcc_handler.exe --action data-collect --output C:\Exports\wxcc_data.csv
```

The registered application's `config_path` is passed to the Login action when configured. Otherwise, WXCC Handler uses `wxcc_config.json` beside its executable.

## OAuth login

Set `redirect_uri` in `wxcc_config.json` to the exact localhost callback URI registered in the Webex Integration. The handler selects HTTP or HTTPS and binds the configured port automatically. For HTTPS, also configure `callback_tls_cert_path` and `callback_tls_key_path` to a browser-trusted PEM certificate and matching private key. For example:

```text
http://127.0.0.1:8765/callback
```

The handler listens only on the loopback interface and waits up to three minutes for the callback. HTTPS callbacks use the configured TLS certificate and private key; the browser must trust the certificate. The callback path and OAuth `state` are validated before the authorization code is exchanged. The browser shows a completion page after tokens are saved.

CLI login is also available:

```powershell
wxcc_handler.exe auth login
```

Manual `auth authorize-url` and `auth exchange-code` commands are intentionally not exposed. Use the interactive login flow instead. Token refresh and status remain available through `auth refresh` and `auth status`.

## Data Collection

Configure `org_id` and `api_base_url`, then run:

```powershell
wxcc_handler.exe data collect
wxcc_handler.exe data collect --output C:\Exports\wxcc_data.csv
```

The default output is `wxcc_data.csv` beside the executable. Relative output paths are also resolved beside the executable. The command refreshes an access token when it is missing or expires within five minutes.

Collection uses the current v2 list resources for Sites, Teams, Skill Profiles, Users, Contact Service Queues, Agent/Desktop Profiles, and Multimedia Profiles. It retrieves full Queue and Team resources because the June 1, 2026 API change removed relationship arrays from list responses. User and skill-profile details are retrieved where an ID is available. Skill-based queue membership is taken from Cisco's per-user skill-queue mapping endpoint rather than reimplementing skill eligibility.

The primary CSV is flat, UTF-8 with BOM, and contains one row per member-per-queue relationship. Source IDs are retained. Skill sets are serialized into one semicolon-delimited column. Last-login and creation timestamps are included when the API returns them; otherwise the corresponding field is blank. A queue with no members is still exported as one row, with all member columns blank.

A second file, `wxcc_users.csv`, is written beside the primary output. It contains one row for every user returned by List Users, including users with no queue or team membership. Its columns are discovered dynamically from the union of all user List and Get-by-ID response fields, so additional API fields are retained without code changes. Nested objects are flattened into dotted column names; arrays are preserved as JSON values. The file also retains the complete raw List and Detail JSON in dedicated columns, a recursively merged user view, and collection metadata for detail-fetch status/errors, CI user ID, site/profile values, team IDs/names, queue IDs/names, and skill-based queue IDs. If an individual user detail request fails, collection continues and the List response is still exported with the failure recorded. User-detail requests honor HTTP 429 Retry-After with bounded exponential backoff.

When `--output` is a CSV file path, `wxcc_users.csv` is written in the same directory. If the primary output itself is named `wxcc_users.csv`, the additional file is named `wxcc_users_details.csv` to avoid overwriting it.

Primary CSV columns: `site_id`, `site_name`, `queue_id`, `queue_name`, `queue_type`, `member_id`, `member_email`, `member_name`, `member_skill_profile_id`, `member_skill_profile_name`, `member_skill_sets`, `member_last_login`, `member_created_at`.

### Analyzer

- Automatically discover reports and cache report IDs, parameters, and filters in local JSON.
- Provide a separate analyzer reports sync command.
- Execute reports for selected start/end dates and filters.
- CSV and XLSX output are required from the first release.
- If Saved Analyzer Reports cannot be discovered and executed through documented APIs, build equivalent reports through the official Search GraphQL API using locally stored report definitions. Do not automate the Analyzer UI or use undocumented endpoints.

### User Provisioning

- Input records include email and full name. First name is the first two words; last name is the remaining words.
- Create users through a supported provisioning API, then perform supported WxCC assignments for site, team, and one skill profile.
- If an email already exists, skip the user entirely, make no changes, and record an error that the email already exists.
- A failure in one step must not roll back successful earlier steps, prevent later steps for that user, or stop subsequent users. Preserve the original error details.
- Do not assume SCIM / Control Hub creation automatically completes WxCC provisioning or assignment; verify supported synchronization and assignment APIs first.

## Granted OAuth scope coverage

The current integration scope set shown in the deployment configuration is supported as follows:

| Granted scope | Handler operation / behavior |
| --- | --- |
| `cjp:config_read` | WxCC inventory, user detail, and collection of Sites, Teams, Users, Queues, Skill Profiles, Agent/Desktop Profiles, and Multimedia Profiles. |
| `cjp:config_write` | WxCC user assignment updates, including Site, Team, Skill Profile, Agent Profile, Multimedia Profile, and Contact Center capability flags. |
| `identity:people_read` | Read all Webex organization users through SCIM 2.0. |
| `identity:people_rw` | Create, update, activate, and deactivate Webex organization users through SCIM 2.0; also permits SCIM reads. |
| `spark-admin:people_read` | Granted for Webex Admin People API read access; the Manager's organization-wide user inventory currently uses SCIM with `identity:people_read` / `identity:people_rw` instead. |
| `spark-admin:people_write` | Required for Webex user license assignment through the Licenses API; paired with `spark-admin:licenses_read` to validate selected license IDs. |
| `spark-admin:licenses_read` | Read the organization license catalog and validate license IDs before assignment. |
| `spark-admin:locations_read` | Read the current Webex Locations catalog through `GET /v1/locations`. |
| `spark-admin:workspaces_read` | Read the organization Workspaces catalog through `GET /v1/workspaces`. |
| `spark-admin:places_read` | Read the organization Places catalog through `GET /v1/places`. |
| `spark-admin:workspace_locations_read` | Legacy read permission; the Workspace Locations API is deprecated. The handler uses the supported Locations API and `spark-admin:locations_read` instead. |
| `spark:kms` | Present in the OAuth grant but not used by CRM Manager or the current WxCC provisioning workflows; no KMS operation is exposed. |

The Webex Admin catalog process operations are `webex-locations-list`, `webex-workspaces-list`, and `webex-places-list`. Runner exposes them at `GET /api/webex/locations`, `GET /api/webex/workspaces`, and `GET /api/webex/places`. Each request is executed by `wxcc_handler`; Runner does not call Webex APIs directly.

The SCIM implementation checks the actual granted scopes `identity:people_read` and `identity:people_rw`. It does not require the separate `Identity:SCIM` scope, which is not present in the current screenshot. Write operations require `identity:people_rw`; read operations accept `identity:people_read` or `identity:people_rw`.

Only read operations are exposed for Locations, Workspaces, and Places because the current grant does not include their corresponding write scopes. No create/update/delete operation is enabled for those resources. Workspace Locations is deprecated by Cisco (decommissioned November 30, 2024); use Locations and `locationId` instead.

## Status

- Phase 1 implements the process package, local config initialization/validation, OAuth URL generation, authorization-code exchange, refresh-token handling, and token status.
- Phase 2 implements Contact Center data collection and CSV export.
- Runner process mode supports WxCC inventory, Webex organization SCIM inventory, Webex license catalog reads/assignment, SCIM user lifecycle, and WxCC user detail/assignment updates.
- Webex SCIM process operations support organization user creation, partial updates to first name, last name, display name, and title, plus activate/deactivate through the SCIM active attribute. They require the explicit Identity:SCIM scope and organization administrator permissions.
- SCIM create checks for an existing userName first and returns an explicit already-exists result without modifying that account. A retry after an uncertain create outcome must first inspect remote state.
- SCIM user creation does not automatically provision a WxCC agent or assign Contact Center profiles. The integrated Runner workflow assigns the Contact Center license, waits for synchronization, then updates the WxCC user through the supported full-resource PUT.
- Webex license assignment is implemented through the Admin Licenses API with explicit `spark-admin:people_write` and `spark-admin:licenses_read` scopes. The backend validates selected IDs against the organization catalog and returns HTTP 206 partial-success details without treating it as a total failure.
- WxCC user detail and assignment updates are implemented through Get User by ID and full-resource PUT. Supported fields include Site, Teams, Skill Profile, Desktop/Agent Profile, Multimedia Profile, Contact Center enabled, Agent capabilities, and Supervisor capabilities. The update reads the full resource first to preserve omitted fields.
- A Webex user with a Contact Center license appears in the WxCC user list after synchronization (allow roughly 30 seconds); assignment updates are a separate operation. CRM user mutations and Analyzer remain unimplemented.


## API version and OAuth scope rules

- Use v2 List endpoints for Sites, Teams, Skill Profiles, Users, Contact Service Queues, Agent/Desktop Profiles, and Multimedia Profiles where documented. Get-by-ID routes for User, Skill Profile, Agent/Desktop Profile, and Multimedia Profile are unversioned (`/user/{id}`, `/skill-profile/{id}`, `/agent-profile/{id}`, `/multimedia-profile/{id}`); do not add `/v2` to those detail routes. The legacy List Skill Profile v1 endpoint was deprecated and subsequently retired.
- Configuration read operations require cjp:config_read. Configuration write operations require cjp:config_write. Search GraphQL requires cjp:config or cjp:config_read and an Administrator or Supervisor role. Request only the scopes required by the enabled commands.
- For Contact Service Queues, the list response no longer includes the full agents array; retrieve each queue's detail resource when the collection requires that relationship.


### Webex organization user lifecycle via SCIM

The backend process allowlist includes:

- `webex-org-users-list`: SCIM 2.0 organization user inventory.
- `webex-user-create`: creates a basic organization identity from email and full name. The first two words form `name.givenName`; remaining words form `name.familyName`. Existing usernames are returned as an explicit no-change duplicate result.
- `webex-user-update`: supports only `first_name`, `last_name`, `display_name`, and `title` partial updates.
- `webex-user-status`: updates SCIM `active` to true or false.

These SCIM operations require the exact `Identity:SCIM` scope. They do not assign Webex licenses or provision a Contact Center agent. A successful SCIM create is only an organization identity; continue with the separate license assignment and WxCC synchronization/assignment steps when Contact Center provisioning is selected.


Webex license authorization: `GET /v1/licenses` requires `spark-admin:licenses_read`. `PATCH /v1/licenses/users` requires `spark-admin:people_write` and accepts an email/person ID plus license IDs with `operation: add`. The backend validates license IDs against the current catalog and preserves HTTP 206 partial-success responses. Cisco notes that the patch response may still show old licenses, so readback is required before declaring assignment verified. The Contact Center UUID stored in `org_id` is not passed as the Admin API's base64 Webex `orgId`; the authorized token determines the Admin organization.

### WxCC user assignments

- `wxcc-user-get` reads the complete Contact Center user resource by ID. This is required because list responses omit some relationship arrays.
- `wxcc-user-update` retrieves the current user, changes only supported assignment/status fields, then sends the full resource with PUT to `/organization/{orgId}/user/{id}`. Supported fields: `active` (user active/suspended status), `siteId`, `teamIds`, `skillProfileId`, `agentProfileId`, `multimediaProfileId`, `contactCenterEnabled`, `agentCapabilitiesEnabled`, and `supervisorCapabilitiesEnabled`.
- `active` is distinct from `contactCenterEnabled`: suspending a WxCC user sets `active=false` and preserves Contact Center access/capability configuration; enabling/disabling Contact Center changes only `contactCenterEnabled` and its required capability flags.
- Enabling Contact Center requires at least one of agent or supervisor capabilities enabled in the same resource.
- List catalogs include `v2/agent-profile` (Desktop Profile), `v2/multimedia-profile`, and `v2/skill-profile`.
- User create is not a WxCC create endpoint: create the Webex organization identity, assign the Contact Center license, wait for synchronization, then configure the resulting WxCC user. Never mark provisioning complete before each step is verified.


### Runner provisioning sequence

1. Create or confirm the Webex organization identity through SCIM.
2. Assign the required Webex Contact Center license using the Admin Licenses API.
3. Allow the Contact Center synchronization delay (typically about 30 seconds), then refresh the WxCC user inventory.
4. Retrieve the complete WxCC user resource by ID and update Site, Teams, Skill Profile, Desktop/Agent Profile, Multimedia Profile, and capability flags with a full-resource PUT.
5. If any step is partial or has an unknown remote outcome, stop automatic progression and verify remote state before retrying. Runner does not claim end-to-end success until all requested steps are confirmed.
