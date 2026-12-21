use jiff::civil::{Date, DateTime, Time};
use std::path::{Path, PathBuf};
use tracing::info;
use walkdir::WalkDir;

#[derive(Debug)]
pub struct FileInfo {
    pub path: PathBuf,
    pub dt: DateTime,
}

pub fn discover_new_files(
    download_dir_path: &Path,
    process_from: Option<DateTime>,
) -> Vec<FileInfo> {
    let mut new_files = Vec::new();

    for entry in WalkDir::new(download_dir_path)
        .into_iter()
        .filter_map(|entry| entry.ok())
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let fname = entry.file_name().to_string_lossy().to_string();
        if fname.starts_with("~$") || !fname.to_lowercase().contains("average patients seen") {
            continue;
        }
        let ext = entry
            .path()
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("")
            .to_lowercase();
        if !["xlsx", "xlsm", "xlsb", "xls"].contains(&ext.as_str()) {
            continue;
        }

        let base = fname
            .rsplit_once('.')
            .map_or(fname.as_str(), |(stem, _)| stem);
        let parts: Vec<&str> = base.split('_').collect();
        if parts.len() < 2 {
            continue;
        }

        let date_str = parts[parts.len() - 2].trim();
        let time_str: String = parts[parts.len() - 1]
            .chars()
            .filter(char::is_ascii_digit)
            .collect();
        if time_str.len() != 6 {
            continue;
        }

        let Ok(date) = Date::strptime("%d-%m-%Y", date_str) else {
            continue;
        };
        let Ok(time) = Time::strptime("%H%M%S", &time_str) else {
            continue;
        };
        let dt = time.to_datetime(date);

        if process_from.is_none_or(|threshold| dt >= threshold) {
            new_files.push(FileInfo {
                path: entry.path().to_path_buf(),
                dt,
            });
        }
    }

    new_files.sort_by_key(|file| file.dt);
    info!("Found {} new files to process", new_files.len());
    new_files
}
