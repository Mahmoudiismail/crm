# Yasweb API Access Token Propagation and Refresh

## Problem evidence

The 2026-11-30 Yasweb run log reports that `Authentication/SignIn` completed and that the API client detected an authentication failure at `MISManager/GetMISReportList`. It then repeated login once, but the retried request still failed with HTTP 401 and the server message: `The access token provided is empty or not valid.`

The current `apps/yasweb/src/yasweb/api.rs` extracts and validates `tokenData.accessToken` during `login_inner`, but binds it to `_access_token` and discards it. `ApiSession` stores only employee/site identifiers and a generation counter. `request_once` sends `x-tenant-id` but no access-token header, including on MIS requests and after a successful re-login. Consequently, the one retry repeats the same unauthenticated request.

The historical HAR-derived documentation says the captured MIS requests did not include Cookie or Authorization headers. The new production log is contrary evidence from the currently deployed API. This change adopts the standard `Authorization: Bearer <accessToken>` contract indicated by the server's explicit access-token rejection. Live validation against the deployed Yasweb service remains necessary; no token values may be logged.

## Scope

1. Store the non-empty access token in the in-memory `ApiSession`. Keep it out of persistent configuration and all logs.
2. Attach `Authorization: Bearer <token>` only to MIS API requests. Authentication bootstrap calls (`LoginMode`, `Sites/ByUser`, `SignIn`) must remain unauthenticated by that token.
3. Capture the session generation and token atomically before each MIS request.
4. On HTTP 401/403, serialize re-login under the existing session mutex. If another report already refreshed the session, reuse its current token rather than logging in again.
5. Retry the original request exactly once with the current session token. A second 401/403 must surface as an error and must not trigger another login loop.
6. Add regression coverage that exercises a rejected old token, a single login sequence, and a successful retry carrying the refreshed token. Also verify authentication bootstrap requests do not receive the MIS bearer header.
7. Update Yasweb operational documentation to describe the token propagation and clarify the difference between the historical HAR and the newer deployed behavior.

## Security and compatibility

- Never log, persist, or include access-token values in error messages or debug output.
- Do not change browser-mode behavior, report payloads, endpoint paths, tenant header behavior, or retry count.
- Do not add dependencies.
- Keep the token in memory only for the lifetime of the API client.

## Verification

- Add a local mock-HTTP regression test for the full 401 -> re-login -> retry path.
- Run `cargo fmt --all -- --check`.
- Run `cargo clippy -p yasweb --all-targets --all-features --locked -- -D warnings`.
- Run `cargo test -p yasweb --all-targets --all-features --locked`.
- Review the complete diff for token leakage, concurrency races, and unintended changes.
- Use GitHub Actions as the authoritative Windows CI verification. A successful CI run does not replace live validation against the deployed Yasweb endpoint.
- Submit one PR to `main`; do not merge it without separate explicit authorization.
