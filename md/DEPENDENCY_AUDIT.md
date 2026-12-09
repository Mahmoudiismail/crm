# Dependency Reputation Audit (historical notes: April 2026; advisory review: October 14, 2026)

This document provides a reputation and trust audit of the primary dependencies used in the CRM Tool. All identified crates are well-established, high-reputation components of the Rust ecosystem.

The Cargo workspace now keeps executable-only dependencies with their owning packages: CLI parsing is declared by each app package, and Runner-only GUI dependencies (`muda`, `tray-icon`, and `winit`) live under `apps/runner`. `crm_tool` remains the shared contract and utility library; application implementation dependencies are declared by their owning packages. The dependency versions listed below are historical audit snapshots, not a guarantee that every crate is a direct dependency of the root package.

## Process-based dependency ownership (November 2026)

The workspace now enforces package ownership rather than compiling every application implementation through the shared crate:

- `crm_tool` contains only the shared manifest contract, common utilities, and the generic managed-script engine.
- CRM, Runner, Tasker, Yasweb, and CRM Updater declare their own implementation dependencies in their respective `apps/<package>/Cargo.toml` files.
- No executable package depends on another executable package.
- Tasker and CRM Updater own separate PowerShell template catalogs; the shared ScriptManager does not embed either application's scripts.
- Windows-only dependencies are scoped to the owning application: CRM DPAPI integration and Runner tray/window integration.

Use `cargo tree -p <package> -e normal --depth 1` to inspect a package's direct dependency boundary. Cargo manifests and the lockfile are the source of truth; the historical reputation tables below are not a current direct-dependency inventory.

## Test-only dependency scope (December 2026)

- Runner's `reqwest` dependency is declared under `[dev-dependencies]`: the production Runner source does not use the HTTP client, while Runner tests use `reqwest::Client` for the local GUI-server test.
- Tasker's `regex` dependency is declared under `[dev-dependencies]`: the only repository source use is an assertion in a unit test; production Tasker code does not depend on it.
- These moves do not remove either crate from `Cargo.lock`; they remove them from the corresponding production dependency graphs. The workspace CI remains responsible for validating the manifests and lockfile.

## Security advisory remediation (December 2026)

- Direct workspace declarations of `serde_json` are pinned to the patched `1.0.157` baseline. The prior lockfile resolved `1.0.154`, which triggered three RustSec vulnerabilities in the CI audit. GitHub Actions refreshed and committed `Cargo.lock` with `serde_json 1.0.157`; a fresh audit run validates that resolved lockfile.

## Core Infrastructure & Async Runtime

| Dependency | Version | Reputation Summary |
| :--- | :--- | :--- |
| **tokio** | 1.52.0 | **Gold Standard.** The most widely used asynchronous runtime in Rust. |
| **reqwest** | 0.13.2 | **Industry Standard.** The most popular high-level HTTP client for Rust. |
| **futures-util** | 0.3.32 | **Essential.** Core utilities for working with asynchronous streams and futures. |

## Data Handling & Serialization

| Dependency | Version | Reputation Summary |
| :--- | :--- | :--- |
| **serde** | 1.0.228 | **Ubiquitous.** The universal serialization framework for Rust. |
| **serde_json** | 1.0.149 | **Ubiquitous.** The standard crate for handling JSON data in Rust. |
| **urlencoding** | 2.1.3 | **Reliable.** Simple, highly trusted crate for URL percent-encoding. |
| **base64** | 0.22.1 | **Standard.** The most common crate for base64 encoding/decoding. |
| **hex** | 0.4.3 | **Standard.** The most common crate for hexadecimal encoding/decoding. |

## Diagnostics & Error Handling

| Dependency | Version | Reputation Summary |
| :--- | :--- | :--- |
| **anyhow** | 1.0.102 | **Highly Recommended.** The standard for flexible error handling in apps. |
| **tracing** | 0.1.44 | **Modern Standard.** Primary framework for structured logging. |
| **tracing-subscriber** | 0.3.23 | **Standard.** Plumbing for collecting and formatting `tracing` logs. |
| **tracing-appender** | 0.2.4 | **Trusted.** Utilities for log file rotation. |

## Utilities & System Integration

| Dependency | Version | Reputation Summary |
| :--- | :--- | :--- |
| **chrono** | 0.4.44 | **Industry Standard.** The primary date and time library. |
| **chrono-tz** | 0.10.4 | **Standard.** The go-to library for IANA timezone support. |
| **rand** | 0.10.1 | **Standard.** Official and most trusted crate for RNG. |
| **open** | 5.3.3 | **Reliable.** Lightweight crate for opening files/URLs in default apps. |
| **num-bigint** | 0.4.6 | **Standard.** Trusted way to handle arbitrarily large integers. |

## Security & Cryptography

| Dependency | Version | Reputation Summary |
| :--- | :--- | :--- |
| **sha2** | 0.11 | **Standard.** Part of RustCrypto; official SHA-2 implementation. |
| **hmac** | 0.13 | **Standard.** Part of RustCrypto; official HMAC implementation. |

## GUI & Browser Automation

| Dependency | Version | Reputation Summary |
| :--- | :--- | :--- |
| **headless_chrome** | 1.0.21 | **High Reputation.** Popular Rust-native way to control Chrome via DevTools. |
| **winit** | 0.30.12 | **Industry Standard.** Primary crate for cross-platform window handling. |
| **tray-icon** | 0.22 | **High Reputation.** Developed by the Tauri team for tray management. |
| **muda** | 0.17.2 | **High Reputation.** Developed by the Tauri team for menu management. |

## RustSec advisory-ignore review (October 14, 2026)

This is a configuration review against the current `Cargo.lock` and the public RustSec advisory index. It is not a completed `cargo audit` or `cargo deny` run; the repository-mandated INTERNAL Code Review capability is unavailable in this environment, so runtime/build verification has not been performed here.

### Confirmed findings

| Advisory | Current evidence | Disposition |
| --- | --- | --- |
| RUSTSEC-2026-0194 | The original lockfile's `wayland-scanner 0.31.10` required `quick-xml 0.39.4`; this branch updates it to `wayland-scanner 0.31.11`, which requires `quick-xml ^0.41`. | The vulnerable lockfile path was updated to the fixed `quick-xml 0.41.0` family. Still requires cargo audit/deny and CI verification. |
| RUSTSEC-2026-0195 | Same original `quick-xml 0.39.4` dependency path; fixed by the same `wayland-scanner 0.31.11` lockfile update, subject to verification. | Removed from `deny.toml`; confirm with cargo audit/deny and CI. |
| RUSTSEC-2026-0192 | `Cargo.lock` contains `ttf-parser 0.25.1`; RustSec classifies this advisory as informational/unmaintained, with no fixed version stated. | Keep only as a documented maintenance exception while evaluating a maintained alternative or dependency upgrade. |
| RUSTSEC-2024-0370 | `Cargo.lock` contains `proc-macro-error 1.0.4`; RustSec classifies it as unmaintained. | Keep only as a documented exception while tracing the transitive build-time dependency and evaluating an upstream upgrade path. |
| RUSTSEC-2024-0412, -0413, -0415, -0416, -0418, -0419, -0420 | The public RustSec advisory index marks these advisories as withdrawn. | Removed from `deny.toml`; re-run cargo-deny to confirm the current toolchain accepts the configuration. |

### CI enforcement added (October 24, 2026)

The pull-request test workflow now runs both `cargo audit` and `cargo deny check advisories`. The first CI run on this change must be inspected; this document does not claim either check has passed yet. The release workflow also tests the generated ZIP archive and verifies that every selected executable is present and non-empty before publishing it. Archive integrity/content checks do not authenticate the publisher; see `md/PRODUCTION_READINESS.md` for that remaining release blocker.

### Required follow-up

1. Verify the lockfile update from `wayland-scanner 0.31.10` to `0.31.11` using `cargo check --locked` and `cargo tree -i quick-xml`; ensure no `quick-xml 0.39.4` remains.
2. Run `cargo deny check advisories` and `cargo audit` on the resulting lockfile.
3. Revisit the informational ignores after confirming which dependency paths bring in `ttf-parser` and `proc-macro-error`.
4. Refresh the version table above after the next dependency audit; the April 2026 version table below is historical and must not be read as a current inventory. The lockfile edit has not yet been validated by Cargo.

### Sources

- RustSec advisory index: https://rustsec.org/advisories/
- RUSTSEC-2026-0194: https://rustsec.org/advisories/RUSTSEC-2026-0194.html
- RUSTSEC-2026-0195: https://rustsec.org/advisories/RUSTSEC-2026-0195.html
- RUSTSEC-2026-0192: https://rustsec.org/advisories/RUSTSEC-2026-0192.html
- RUSTSEC-2024-0370: https://rustsec.org/advisories/RUSTSEC-2024-0370.html

## Historical verdict (April 2026)
The dependency reputation notes above were written in April 2026 and are not proof that all dependencies are currently maintained or vulnerability-free.
