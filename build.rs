use std::process::Command;

fn command_output(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let value = String::from_utf8(output.stdout).ok()?;
    let value = value.trim().to_ascii_lowercase();
    (!value.is_empty()).then_some(value)
}

fn valid_commit_sha(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn main() {
    for path in [
        "src",
        "apps",
        "Cargo.toml",
        "Cargo.lock",
        ".git/HEAD",
        ".git/index",
        ".git/refs",
        ".git/packed-refs",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    for key in ["GITHUB_SHA", "PROFILE", "TARGET"] {
        println!("cargo:rerun-if-env-changed={key}");
    }

    // The checked-out HEAD is authoritative: GITHUB_SHA can be a synthetic
    // merge commit in pull-request workflows that explicitly check out the PR head.
    let commit_sha = command_output("git", &["rev-parse", "HEAD"])
        .filter(|value| valid_commit_sha(value))
        .or_else(|| {
            std::env::var("GITHUB_SHA")
                .ok()
                .map(|value| value.trim().to_ascii_lowercase())
                .filter(|value| valid_commit_sha(value))
        })
        .unwrap_or_else(|| {
            panic!(
                "Cannot determine a valid full Git commit SHA. Build from a Git checkout or set GITHUB_SHA to a full 40/64-character hexadecimal commit."
            )
        });

    let dirty = match Command::new("git")
        .args(["status", "--porcelain", "--untracked-files=normal"])
        .output()
    {
        Ok(output) if output.status.success() => {
            if output.stdout.is_empty() {
                "false"
            } else {
                "true"
            }
        }
        _ => "unavailable",
    };

    let build_time = chrono::Utc::now();
    println!("cargo:rustc-env=GIT_COMMIT_SHA={commit_sha}");
    println!("cargo:rustc-env=BUILD_TIME_UTC={}", build_time.to_rfc3339());
    // Preserve the legacy display value used by the Runner GUI.
    println!(
        "cargo:rustc-env=BUILD_TIME={}",
        build_time.format("%d%m%Y%H%M%S")
    );
    println!(
        "cargo:rustc-env=BUILD_PROFILE={}",
        std::env::var("PROFILE").expect("Cargo did not provide PROFILE to build.rs")
    );
    println!(
        "cargo:rustc-env=BUILD_TARGET={}",
        std::env::var("TARGET").expect("Cargo did not provide TARGET to build.rs")
    );
    println!("cargo:rustc-env=BUILD_DIRTY={dirty}");
}
