use crate::utils::FileCleanupGuard;
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use tracing::{info, warn};
use zip::ZipArchive;

#[derive(Serialize)]
struct AppToStop {
    process_name: String,
    target_paths: Vec<String>,
}

#[derive(Serialize)]
struct FileReplacement {
    source_path: String,
    destination_path: String,
}

#[derive(Serialize)]
struct RestartApp {
    destination_path: String,
    working_directory: String,
    autostart: bool,
    restart_args: Vec<String>,
}

#[derive(Serialize)]
struct UpdaterPayload {
    apps_to_stop: Vec<AppToStop>,
    file_replacements: Vec<FileReplacement>,
    restart_apps: Vec<RestartApp>,
}

pub fn process_update_pipeline(config: &crate::crm_updater::config::UpdaterConfig) -> Result<()> {
    info!("Starting update pipeline.");

    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));

    let downloads_dir_buf = exe_dir.join(&config.downloads_dir);
    let downloads_dir = downloads_dir_buf.as_path();

    if !downloads_dir.exists() {
        fs::create_dir_all(downloads_dir)?;
    }

    // 1. Prefer a fresh update ZIP from Outlook Drafts. If Outlook has no draft,
    // allow already-extracted application binaries in downloads/ to be applied.
    let zip_path_opt = download_update_zip_from_drafts(downloads_dir)?;
    let extracted_files = if let Some(zip_path) = zip_path_opt {
        let _zip_guard = FileCleanupGuard::new(&zip_path);
        info!(
            "Found update package {:?}; extracting into {:?}",
            zip_path, downloads_dir
        );
        let files = extract_zip(&zip_path, downloads_dir, b"123456")?;
        if files.is_empty() {
            bail!("Update package was empty; no application files were extracted.");
        }
        files
    } else {
        let existing_sources: Vec<PathBuf> = config
            .file_replacement_map
            .iter()
            .map(|entry| downloads_dir.join(&entry.source_file))
            .filter(|path| path.is_file())
            .collect();
        if existing_sources.is_empty() {
            info!("No update draft or staged application files found. Update pipeline finished.");
            return Ok(());
        }
        info!(
            "No Outlook update draft found; using {} application file(s) already staged in downloads.",
            existing_sources.len()
        );
        existing_sources
    };

    // Apply only configured files present in this package; reject unknown files first.
    let selected_entries = select_replacements(config, downloads_dir, &extracted_files)?;
    if selected_entries.is_empty() {
        bail!("Update package did not contain any configured application binaries.");
    }

    // Unblock all extracted files
    for file in &extracted_files {
        unblock_file(file);
    }

    // 3. Generate PowerShell script for shutdown, replace, and restart
    let parent_pid = std::process::id();
    let (ps_script_path, args) =
        generate_update_script(&selected_entries, downloads_dir, parent_pid)?;

    // Execute script as detached process
    execute_detached_powershell(&ps_script_path, &args)?;

    info!("Update script launched. Exiting crm_updater to allow self-replacement.");
    // Return Ok instead of std::process::exit to ensure destructors (like FileCleanupGuard) run.
    Ok(())
}

#[allow(dead_code)]
const SCAN_DRAFTS_TEMPLATE: &str = include_str!("scripts/scan_update_drafts.ps1");

#[cfg(target_os = "windows")]
fn download_update_zip_from_drafts(downloads_dir: &Path) -> Result<Option<PathBuf>> {
    let abs_downloads_dir = std::fs::canonicalize(downloads_dir)
        .map_err(|e| anyhow::anyhow!("Failed to canonicalize downloads directory: {}", e))?;
    let abs_downloads_dir_str = clean_canonicalized_path(&abs_downloads_dir);
    let result_file = tempfile::Builder::new()
        .prefix("scan_drafts_result_")
        .suffix(".txt")
        .tempfile()?;
    let result_path = result_file.path().to_path_buf();
    drop(result_file);

    let run_result = crm_tool::script_manager::ScriptManager::new().run_script_with_args(
        "CRM Updater",
        "scan_update_drafts.ps1",
        SCAN_DRAFTS_TEMPLATE,
        &[
            ("-DownloadsDir", abs_downloads_dir_str.as_str()),
            ("-ResultPath", result_path.to_string_lossy().as_ref()),
        ],
    );
    if let Err(error) = run_result {
        let _ = std::fs::remove_file(&result_path);
        return Err(error.context("Failed to scan Outlook drafts through ScriptManager"));
    }

    let result = std::fs::read_to_string(&result_path)
        .map_err(|e| anyhow::anyhow!("Failed to read Outlook draft scan result: {}", e))?;
    let _ = std::fs::remove_file(&result_path);
    let result = result.trim().trim_start_matches('\u{feff}');
    if let Some(file_path) = result.strip_prefix("FOUND:") {
        return Ok(Some(PathBuf::from(file_path.trim())));
    }
    if result == "NOT_FOUND" {
        return Ok(None);
    }
    anyhow::bail!(
        "Outlook draft scan returned an unexpected result: {}",
        result
    )
}

#[cfg(not(target_os = "windows"))]
fn download_update_zip_from_drafts(_downloads_dir: &Path) -> Result<Option<PathBuf>> {
    Ok(None)
}

fn extract_zip(zip_path: &Path, extract_dir: &Path, password: &[u8]) -> Result<Vec<PathBuf>> {
    let file = fs::File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)?;

    let mut extracted = Vec::new();

    for i in 0..archive.len() {
        let mut file = match archive.by_index_decrypt(i, password) {
            Ok(f) => f,
            Err(e) => bail!("Failed to decrypt zip file: {:?}", e),
        };

        let outpath = match file.enclosed_name() {
            Some(path) => extract_dir.join(path),
            None => continue,
        };

        if file.name()?.ends_with('/') {
            fs::create_dir_all(&outpath)?;
        } else {
            if let Some(p) = outpath.parent() {
                if !p.exists() {
                    fs::create_dir_all(p)?;
                }
            }
            let mut outfile = fs::File::create(&outpath)?;
            std::io::copy(&mut file, &mut outfile)?;
            extracted.push(outpath);
        }
    }

    Ok(extracted)
}

fn select_replacements(
    config: &crate::crm_updater::config::UpdaterConfig,
    downloads_dir: &Path,
    extracted_files: &[PathBuf],
) -> Result<Vec<crate::crm_updater::config::ReplacementMapEntry>> {
    let configured_sources: HashSet<&Path> = config
        .file_replacement_map
        .iter()
        .map(|entry| Path::new(&entry.source_file))
        .collect();
    let mut matched = HashSet::new();
    for file in extracted_files {
        let relative = file.strip_prefix(downloads_dir).with_context(|| {
            format!(
                "Update file is outside downloads directory: {}",
                file.display()
            )
        })?;
        if !configured_sources.contains(relative) {
            bail!(
                "Update package contains an unconfigured file: {}",
                relative.display()
            );
        }
        if !matched.insert(relative.to_path_buf()) {
            bail!(
                "Update package contains a duplicate file: {}",
                relative.display()
            );
        }
    }
    let mut selected = Vec::new();
    for entry in &config.file_replacement_map {
        let staged = downloads_dir.join(&entry.source_file);
        if extracted_files.iter().any(|file| file == &staged) {
            if selected
                .iter()
                .any(|item: &crate::crm_updater::config::ReplacementMapEntry| {
                    item.source_file == entry.source_file
                })
            {
                bail!(
                    "Multiple configured applications use the same source file: {}",
                    entry.source_file
                );
            }
            selected.push(entry.clone());
        }
    }
    if selected.len() != matched.len() {
        bail!("Update package has an ambiguous source-file mapping.");
    }
    Ok(selected)
}

fn unblock_file(path: &Path) {
    let path_string = path.to_string_lossy().into_owned();
    let result = crm_tool::script_manager::ScriptManager::new().run_script_with_args(
        "CRM Updater",
        "unblock_file.ps1",
        include_str!("scripts/unblock_file.ps1"),
        &[("-LiteralPath", path_string.as_str())],
    );

    if let Err(error) = result {
        warn!(
            "Failed to unblock extracted file {:?} through ScriptManager: {}",
            path, error
        );
    }
}

fn clean_canonicalized_path(path: &Path) -> String {
    let path_str = path.display().to_string();
    path_str
        .strip_prefix(r"\\?\")
        .unwrap_or(&path_str)
        .to_string()
}

fn resolve_target_dir(exe_dir: &Path, target_path: &str) -> PathBuf {
    exe_dir.join(target_path)
}

const UPDATE_SCRIPT_TEMPLATE: &str = include_str!("scripts/apply_update.ps1");

fn generate_update_script(
    entries: &[crate::crm_updater::config::ReplacementMapEntry],
    downloads_dir: &Path,
    parent_pid: u32,
) -> Result<(PathBuf, Vec<(String, String)>)> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));

    let log_path = clean_canonicalized_path(&exe_dir.join("updater_detached.log"));
    let abs_downloads_dir = std::fs::canonicalize(downloads_dir)?;
    let downloads_dir_str = clean_canonicalized_path(&abs_downloads_dir);

    let mut apps_to_stop_map: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();

    let mut file_replacements = Vec::new();
    let mut restart_apps = Vec::new();

    for entry in entries {
        let target_dir = resolve_target_dir(&exe_dir, &entry.target_path);
        let abs_target_dir = if target_dir.exists() {
            std::fs::canonicalize(&target_dir).unwrap_or_else(|_| target_dir.to_path_buf())
        } else {
            target_dir.to_path_buf()
        };
        let abs_target_str = clean_canonicalized_path(&abs_target_dir);
        let dst = Path::new(&abs_target_str).join(&entry.executable_name);

        apps_to_stop_map
            .entry(entry.executable_name.clone())
            .or_default()
            .push(dst.display().to_string());

        let src = Path::new(&downloads_dir_str).join(&entry.source_file);
        file_replacements.push(FileReplacement {
            source_path: src.display().to_string(),
            destination_path: dst.display().to_string(),
        });

        restart_apps.push(RestartApp {
            destination_path: dst.display().to_string(),
            working_directory: abs_target_str,
            autostart: entry.autostart,
            restart_args: entry.restart_args.clone().unwrap_or_default(),
        });
    }

    let mut apps_to_stop: Vec<AppToStop> = apps_to_stop_map
        .into_iter()
        .map(|(app_name, target_paths)| {
            let process_name = app_name
                .strip_suffix(".exe")
                .unwrap_or(&app_name)
                .to_string();
            AppToStop {
                process_name,
                target_paths,
            }
        })
        .collect();

    apps_to_stop.sort_by(|a, b| a.process_name.cmp(&b.process_name));

    let payload = UpdaterPayload {
        apps_to_stop,
        file_replacements,
        restart_apps,
    };

    let payload_json = serde_json::to_string(&payload)?;

    let script_path = crm_tool::script_manager::ScriptManager::new()
        .get_or_create_script("CRM Updater", "apply_update.ps1", UPDATE_SCRIPT_TEMPLATE)
        .context("Failed to prepare detached updater script through ScriptManager")?;

    let host_build = crm_tool::utils::build_metadata();
    let host_metadata = serde_json::json!({
        "app_name": "crm_updater",
        "build_commit": host_build.commit_sha,
        "build_time_utc": host_build.build_time_utc,
        "build_profile": host_build.profile,
        "build_target": host_build.target,
        "build_dirty": host_build.dirty,
        "process_id": parent_pid,
        "session_id": crm_tool::utils::process_session_id(),
    });
    let host_metadata_json = serde_json::to_string(&host_metadata)?;

    let args = vec![
        ("-LogPath".to_string(), log_path),
        ("-DownloadsDir".to_string(), downloads_dir_str),
        ("-ParentPid".to_string(), parent_pid.to_string()),
    ];

    let mut map_file = tempfile::Builder::new()
        .prefix("crm_replacement_map_")
        .suffix(".json")
        .tempfile()?;
    map_file.write_all(payload_json.as_bytes())?;
    let (_, path_buf) = map_file.keep()?; // Detached process handles deletion

    let mut final_args = args;
    final_args.push((
        "-ReplacementMapPath".to_string(),
        path_buf.to_string_lossy().to_string(),
    ));
    final_args.push(("-HostMetadataJson".to_string(), host_metadata_json));
    Ok((script_path, final_args))
}

fn execute_detached_powershell(script_path: &Path, args: &[(String, String)]) -> Result<()> {
    let borrowed_args: Vec<(&str, &str)> = args
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    let log_path = args
        .iter()
        .find(|(key, _)| key == "-LogPath")
        .map(|(_, value)| PathBuf::from(value))
        .context("Detached updater launch is missing its -LogPath argument")?;
    if let Some(parent) = log_path.parent() {
        fs::create_dir_all(parent).with_context(|| {
            format!(
                "Failed to create detached updater log directory {}",
                parent.display()
            )
        })?;
    }

    let mut log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .with_context(|| {
            format!(
                "Failed to create detached updater log {}",
                log_path.display()
            )
        })?;
    writeln!(
        log,
        "[{}] RUST LAUNCH REQUEST: script={}; parent_pid={}; argument_names={:?}",
        jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H:%M:%S"),
        script_path.display(),
        std::process::id(),
        args.iter().map(|(key, _)| key).collect::<Vec<_>>()
    )?;
    log.flush()?;

    let process_id = match crm_tool::script_manager::ScriptManager::new()
        .execute_script_detached_with_args(script_path, &borrowed_args)
    {
        Ok(process_id) => process_id,
        Err(error) => {
            writeln!(
                log,
                "[{}] RUST LAUNCH FAILURE: {:#}",
                jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H:%M:%S"),
                error
            )?;
            log.flush()?;
            return Err(error).context("Failed to launch detached PowerShell update process");
        }
    };

    writeln!(
        log,
        "[{}] RUST LAUNCH SUCCESS: powershell_pid={}",
        jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H:%M:%S"),
        process_id
    )?;
    log.flush()?;
    info!(
        "Detached updater PowerShell process launched: pid={}, log={}",
        process_id,
        log_path.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crm_updater::config::{ReplacementMapEntry, UpdaterConfig};
    use std::path::Path;

    #[test]
    fn selective_update_includes_only_packaged_configured_apps() {
        let config = UpdaterConfig {
            downloads_dir: "down".into(),
            runner_logs_dir: "logs".into(),
            log_recipient_email: "test@test.com".into(),
            log_stdout_level: "DEBUG".into(),
            log_file_level: "TRACE".into(),
            file_replacement_map: vec![
                ReplacementMapEntry {
                    source_file: "runner.exe".into(),
                    target_path: ".".into(),
                    executable_name: "runner.exe".into(),
                    restart_args: None,
                    autostart: true,
                },
                ReplacementMapEntry {
                    source_file: "tasker.exe".into(),
                    target_path: ".".into(),
                    executable_name: "tasker.exe".into(),
                    restart_args: None,
                    autostart: true,
                },
            ],
        };
        let temp = tempfile::tempdir().unwrap();
        let runner = temp.path().join("runner.exe");
        fs::write(&runner, b"runner").unwrap();
        let selected = select_replacements(&config, temp.path(), &[runner]).unwrap();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].executable_name, "runner.exe");

        let (_, args) = generate_update_script(&selected, temp.path(), 99999).unwrap();
        let payload: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&args[3].1).unwrap()).unwrap();
        assert_eq!(payload["file_replacements"].as_array().unwrap().len(), 1);
        assert_eq!(payload["restart_apps"].as_array().unwrap().len(), 1);
        assert_eq!(payload["apps_to_stop"].as_array().unwrap().len(), 1);
        assert_eq!(payload["apps_to_stop"][0]["process_name"], "runner");
        fs::remove_file(&args[3].1).unwrap();

        let both = [temp.path().join("runner.exe"), {
            let tasker = temp.path().join("tasker.exe");
            fs::write(&tasker, b"tasker").unwrap();
            tasker
        }];
        let full_selection = select_replacements(&config, temp.path(), &both).unwrap();
        assert_eq!(full_selection.len(), 2);
    }

    #[test]
    fn selective_update_rejects_unconfigured_archive_files() {
        let config = UpdaterConfig {
            downloads_dir: "down".into(),
            runner_logs_dir: "logs".into(),
            log_recipient_email: "test@test.com".into(),
            log_stdout_level: "DEBUG".into(),
            log_file_level: "TRACE".into(),
            file_replacement_map: vec![ReplacementMapEntry {
                source_file: "runner.exe".into(),
                target_path: ".".into(),
                executable_name: "runner.exe".into(),
                restart_args: None,
                autostart: true,
            }],
        };
        let temp = tempfile::tempdir().unwrap();
        let unknown = temp.path().join("unknown.exe");
        fs::write(&unknown, b"unknown").unwrap();
        assert!(select_replacements(&config, temp.path(), &[unknown]).is_err());
    }

    #[test]
    fn test_clean_canonicalized_path() {
        let unc_path = Path::new(r"\\?\C:\test\path");
        assert_eq!(clean_canonicalized_path(unc_path), r"C:\test\path");

        let normal_path = Path::new(r"C:\test\path");
        assert_eq!(clean_canonicalized_path(normal_path), r"C:\test\path");

        let unix_path = Path::new(r"/usr/bin/test");
        assert_eq!(clean_canonicalized_path(unix_path), r"/usr/bin/test");
    }

    #[test]
    fn test_resolve_target_dir() {
        let exe_dir = if cfg!(windows) {
            Path::new(r"C:\App")
        } else {
            Path::new("/App")
        };

        assert_eq!(
            resolve_target_dir(exe_dir, "."),
            if cfg!(windows) {
                Path::new(r"C:\App")
            } else {
                Path::new("/App")
            }
        );

        let expected_rel = if cfg!(windows) {
            Path::new(r"C:\App\data\runner")
        } else {
            Path::new("/App/data/runner")
        };
        assert_eq!(
            resolve_target_dir(
                exe_dir,
                if cfg!(windows) {
                    r"data\runner"
                } else {
                    "data/runner"
                }
            ),
            expected_rel
        );

        let abs_path = if cfg!(windows) {
            r"D:\Programs\Runner"
        } else {
            "/usr/bin/runner"
        };
        assert_eq!(resolve_target_dir(exe_dir, abs_path), Path::new(abs_path));
    }

    #[test]
    fn test_generate_update_script_autostart_logic() {
        let config = UpdaterConfig {
            downloads_dir: "down".to_string(),
            runner_logs_dir: "logs".to_string(),
            log_recipient_email: "test@test.com".to_string(),
            log_stdout_level: "DEBUG".to_string(),
            log_file_level: "TRACE".to_string(),
            file_replacement_map: vec![
                ReplacementMapEntry {
                    source_file: "src1.exe".to_string(),
                    target_path: ".".to_string(),
                    executable_name: "app1.exe".to_string(),
                    restart_args: None,
                    autostart: true,
                },
                ReplacementMapEntry {
                    source_file: "src2.exe".to_string(),
                    target_path: ".".to_string(),
                    executable_name: "app2.exe".to_string(),
                    restart_args: None,
                    autostart: false,
                },
            ],
        };

        let temp_dir = tempfile::tempdir().unwrap();
        let (script_path, args) =
            generate_update_script(&config.file_replacement_map, temp_dir.path(), 99999).unwrap();
        let script_content = std::fs::read_to_string(&script_path).unwrap();

        assert!(script_content.contains("param("));
        assert!(script_content.contains("[string]$ReplacementMapPath"));
        assert!(script_content.contains("[string]$HostMetadataJson"));
        assert!(script_content.contains("--build-info"));
        assert!(script_content.contains("expected_build_commit"));
        assert!(script_content.contains("ConvertFrom-Json"));

        assert_eq!(args.len(), 5);
        assert_eq!(args[0].0, "-LogPath");
        assert_eq!(args[1].0, "-DownloadsDir");
        assert_eq!(args[2].0, "-ParentPid");
        assert_eq!(args[2].1, "99999");
        assert_eq!(args[3].0, "-ReplacementMapPath");
        assert_eq!(args[4].0, "-HostMetadataJson");
        let host_metadata: serde_json::Value = serde_json::from_str(&args[4].1).unwrap();
        assert_eq!(host_metadata["app_name"], "crm_updater");
        assert_eq!(host_metadata["process_id"], 99999);
        assert!(host_metadata["build_commit"]
            .as_str()
            .is_some_and(|sha| sha.len() == 40 || sha.len() == 64));

        let json_val: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&args[3].1).unwrap()).unwrap();
        assert_eq!(json_val["apps_to_stop"][0]["process_name"], "app1");
        assert_eq!(json_val["restart_apps"][0]["autostart"], true);
        assert_eq!(json_val["restart_apps"][1]["autostart"], false);
        std::fs::remove_file(&args[3].1).unwrap();
    }

    #[test]
    fn update_script_preflights_replacements_before_stopping_apps() {
        let script = include_str!("scripts/apply_update.ps1");
        let preflight = script
            .find("# Validate the entire replacement set before stopping any application.")
            .expect("replacement preflight should exist");
        let stop_apps = script
            .find("if ($Config.apps_to_stop)")
            .expect("process-stop phase should exist");
        assert!(
            preflight < stop_apps,
            "all replacement sources and destinations must be checked before stopping apps"
        );
        assert!(script.contains("Required update source file is missing"));
        assert!(script.contains("Destination directory does not exist"));
    }

    #[test]
    fn update_script_stages_verifies_and_rolls_back_partial_replacements() {
        let script = include_str!("scripts/apply_update.ps1");
        assert!(script.contains("$StagedPath = Join-Path"));
        assert!(script.contains("$BackupPath = Join-Path"));
        assert!(script.contains("Staged file verification failed"));
        assert!(script.contains("function Get-Sha256Hash"));
        assert!(!script.contains("Get-FileHash"));
        assert!(script.contains("$ReplacementPhaseComplete = $true"));
        assert!(script.contains("if (-not $ReplacementPhaseComplete)"));
        assert!(script.contains("Stopped newly started process"));
        assert!(script.contains("Rollback restarted original executable"));
        // Rollback restores the previous runtime state, independent of autostart policy.
        assert!(script.contains(
            "if ($WasRunning -and (Test-Path -LiteralPath $App.destination_path -PathType Leaf))"
        ));
        assert!(!script.contains("$WasRunning -and $App.autostart"));
        assert!(script.contains("Rollback restored"));
        assert!(script.contains("Destination verification failed"));
        let replacement_phase = script
            .find("# Stage every replacement beside its destination")
            .expect("staging phase should exist");
        let restart_phase = script
            .find("if ($Config.restart_apps)")
            .expect("restart phase should exist");
        let completion_phase = script
            .find("# A successful restart is the commit point for the update.")
            .expect("restart success must be the update commit point");
        let backup_cleanup = script
            .find("# Backups are retained until all requested processes have started.")
            .expect("backups must be retained through process restart");
        assert!(replacement_phase < restart_phase);
        assert!(restart_phase < completion_phase);
        assert!(completion_phase < backup_cleanup);
    }

    #[test]
    fn detached_update_script_logs_before_parsing_host_metadata() {
        let script = include_str!("scripts/apply_update.ps1");
        let bootstrap = script
            .find("DETACHED SCRIPT BOOTSTRAP")
            .expect("bootstrap log must exist");
        let metadata_parse = script
            .find("$HostMetadata = $HostMetadataJson | ConvertFrom-Json")
            .expect("host metadata parsing must exist");
        assert!(bootstrap < metadata_parse);
        assert!(script.contains("$UpdateFailed = $false"));
        assert!(script.contains("$AppliedReplacements = New-Object"));
    }

    #[test]
    fn detached_update_script_verifies_restart_process_creation() {
        let script = include_str!("scripts/apply_update.ps1");
        assert!(script.contains("-PassThru -ErrorAction Stop"));
        assert!(script.contains("process_id=$($StartedProcess.Id)"));
        assert!(script.contains("Updated executable is missing and cannot be restarted"));
    }

    #[cfg(windows)]
    #[test]
    fn updater_restores_running_app_after_restart_failure_for_both_autostart_modes() {
        use std::process::{Child, Command, Stdio};
        use std::time::Duration;

        fn build_helper(directory: &Path, name: &str, commit: &str) -> std::path::PathBuf {
            let source = directory.join(format!("{name}.rs"));
            let executable = directory.join(format!("{name}.exe"));
            let code = format!(
                r###"
                use std::time::Duration;
                const COMMIT: &str = "{commit}";
                fn main() {{
                    if std::env::args().nth(1).as_deref() == Some("--build-info") {{
                        println!(r#"{{{{"build_commit":"{{}}"}}}}"#, COMMIT);
                        return;
                    }}
                    std::thread::sleep(Duration::from_secs(120));
                }}
                "###
            );
            std::fs::write(&source, code).unwrap();
            let output = Command::new("rustc")
                .args(["--edition=2021"])
                .arg(&source)
                .arg("-o")
                .arg(&executable)
                .output()
                .expect("rustc must be available on the Windows CI runner");
            assert!(
                output.status.success(),
                "helper compilation failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            executable
        }

        fn run_scenario(directory: &Path, autostart: bool) {
            let old_executable =
                build_helper(directory, "crm-updater-rollback-fixture", &"c".repeat(40));
            let source_executable = build_helper(directory, "update", &"b".repeat(40));
            let original_bytes = std::fs::read(&old_executable).unwrap();
            let missing_executable = directory.join("missing.exe");
            let replacement_map = directory.join("replacement-map.json");
            let script_path = directory.join("apply_update.ps1");
            let log_path = directory.join("updater.log");

            let config = serde_json::json!({
                "file_replacements": [{
                    "source_path": source_executable,
                    "destination_path": old_executable
                }],
                "apps_to_stop": [{
                    "process_name": "crm-updater-rollback-fixture",
                    "target_paths": [old_executable]
                }],
                "restart_apps": [
                    {
                        "destination_path": old_executable,
                        "working_directory": directory,
                        "autostart": autostart,
                        "restart_args": []
                    },
                    {
                        "destination_path": missing_executable,
                        "working_directory": directory,
                        "autostart": true,
                        "restart_args": []
                    }
                ]
            });
            std::fs::write(&replacement_map, serde_json::to_vec(&config).unwrap()).unwrap();
            std::fs::write(&script_path, include_str!("scripts/apply_update.ps1")).unwrap();

            let mut original_process: Child = Command::new(&old_executable)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            std::thread::sleep(Duration::from_millis(250));

            let host_metadata = serde_json::json!({
                "build_commit": "a".repeat(40),
                "build_time_utc": "2026-12-26T00:00:00Z",
                "build_profile": "test",
                "build_target": "x86_64-pc-windows-msvc",
                "build_dirty": false,
                "process_id": 2,
                "session_id": "test"
            });
            let result = Command::new("powershell.exe")
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                ])
                .arg(&script_path)
                .args(["-LogPath"])
                .arg(&log_path)
                .args(["-DownloadsDir"])
                .arg(directory)
                .args(["-ParentPid", "2147483647", "-ReplacementMapPath"])
                .arg(&replacement_map)
                .args(["-HostMetadataJson", &host_metadata.to_string()])
                .output()
                .expect("PowerShell must be available on the Windows CI runner");

            let _ = original_process.kill();
            let _ = original_process.wait();
            let log = std::fs::read_to_string(&log_path).unwrap_or_default();
            let restored = std::fs::read(&old_executable).unwrap();
            assert!(
                !result.status.success(),
                "the deliberate restart failure must fail the update"
            );
            assert_eq!(
                restored, original_bytes,
                "rollback must restore the original executable bytes"
            );
            assert!(
                log.contains("Rollback restarted original executable"),
                "rollback must restore the app's previous running state; log:\n{log}"
            );
            if autostart {
                assert!(
                    log.contains("Stopped newly started process"),
                    "rollback must stop a newly launched updated process before replacing its executable; log:\n{log}"
                );
            } else {
                assert!(
                    !log.contains("Started '") || log.contains("Autostart is disabled"),
                    "the normal restart phase must respect autostart=false; log:\n{log}"
                );
            }

            // Remove any process restarted by the rollback before the next scenario.
            let cleanup = "Get-Process -Name crm-updater-rollback-fixture -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue";
            let _ = Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command", cleanup])
                .status();
        }

        let directory = tempfile::tempdir().unwrap();
        let first = directory.path().join("autostart-enabled");
        let second = directory.path().join("autostart-disabled");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        run_scenario(&first, true);
        run_scenario(&second, false);
    }

    #[test]
    fn test_unblock_file_injection_safety() {
        let src = include_str!("update.rs");
        let bad_pattern = format!("{}{}", "Unblock-File -Path '", "{}'");
        assert!(
            !src.contains(&bad_pattern),
            "Found vulnerable string interpolation in unblock_file"
        );
        let script = include_str!("scripts/unblock_file.ps1");
        assert!(script.contains("[string]$LiteralPath"));
        assert!(script.contains("Unblock-File -LiteralPath $LiteralPath"));

        let malicious_path =
            Path::new("C:\\temp\\file_with 'single quote' & command; calc.exe.txt");
        unblock_file(malicious_path);
    }
}
