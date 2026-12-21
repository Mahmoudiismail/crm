use anyhow::{Context, Result};
use base64::{engine::general_purpose::STANDARD as Base64Standard, Engine as _};
use futures_util::StreamExt;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncWriteExt, BufWriter};
use tracing::{debug, error, info};

async fn log_crm_download_exchange(
    url: &str,
    status: Option<u16>,
    started: Instant,
    response_bytes: u64,
    outcome: &str,
    error: Option<String>,
) {
    let endpoint = reqwest::Url::parse(url)
        .map(|parsed| parsed.path().to_string())
        .unwrap_or_else(|_| "/download".to_string());
    let event = serde_json::json!({
        "event": "http_exchange",
        "method": "GET",
        "endpoint": endpoint,
        "status": status,
        "duration_ms": started.elapsed().as_millis(),
        "request_body": null,
        "response_body": null,
        "response_bytes": response_bytes,
        "outcome": outcome,
        "error": error
    });
    let _ = tokio::task::spawn_blocking(move || {
        crm_tool::http_diagnostics::write_http_exchange_log("crm", event)
    })
    .await
    .map_err(|error| tracing::error!(%error, "CRM download diagnostics task failed"))
    .and_then(|result| {
        result.map_err(|error| tracing::error!(%error, "CRM download diagnostics write failed"))
    });
}

/// Download a CSV file from a signed URL.
/// - Extracts filename from the URL path (URL-decoded).
/// - Saves to the provided `target_dir` (creating it if missing).
/// - 60-second timeout.
pub async fn download_csv(
    client: &reqwest::Client,
    url: &str,
    report_key: &str,
    target_dir: &Path,
) -> Result<String> {
    let raw_filename = extract_filename(url)?;

    // Ensure the directory exists
    tokio::fs::create_dir_all(target_dir)
        .await
        .with_context(|| format!("Failed to create download directory: {:?}", target_dir))?;

    let (filename, temp_dest_path, dest_path, file) =
        create_unique_temp_file(target_dir, &raw_filename).await?;

    info!("[{}] Downloading CSV to {:?}", report_key, dest_path);

    let request_started = Instant::now();
    let resp = match client
        .get(url)
        .header("accept-encoding", "identity")
        .timeout(Duration::from_secs(60))
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            let safe_error = e.without_url();
            let safe_message = safe_error.to_string();
            log_crm_download_exchange(
                url,
                None,
                request_started,
                0,
                "transport_error",
                Some(safe_message),
            )
            .await;
            let _ = tokio::fs::remove_file(&temp_dest_path).await;
            anyhow::bail!(
                "Failed to GET CSV for report {}: {}",
                report_key,
                safe_error
            );
        }
    };

    let status = resp.status();
    let content_length = resp.content_length();
    if !status.is_success() {
        log_crm_download_exchange(
            url,
            Some(status.as_u16()),
            request_started,
            content_length.unwrap_or_default(),
            "http_error",
            Some(format!("HTTP {}", status)),
        )
        .await;
        let _ = tokio::fs::remove_file(&temp_dest_path).await;
        anyhow::bail!("[{}] Download failed with HTTP {}", report_key, status);
    }
    debug!("[{}] Content-Length: {:?}", report_key, content_length);

    let mut writer = BufWriter::with_capacity(128 * 1024, file);

    let mut stream = resp.bytes_stream();
    let mut downloaded: u64 = 0;

    while let Some(chunk) = stream.next().await {
        let chunk = match chunk {
            Ok(c) => c,
            Err(e) => {
                log_crm_download_exchange(
                    url,
                    Some(status.as_u16()),
                    request_started,
                    downloaded,
                    "response_stream_error",
                    Some(e.to_string()),
                )
                .await;
                let _ = tokio::fs::remove_file(&temp_dest_path).await;
                anyhow::bail!("[{}] Error reading stream: {}", report_key, e);
            }
        };
        if let Err(e) = writer.write_all(&chunk).await {
            let _ = tokio::fs::remove_file(&temp_dest_path).await;
            anyhow::bail!("[{}] Error writing to temp file: {}", report_key, e);
        }
        downloaded += chunk.len() as u64;
    }

    if let Err(e) = writer.flush().await {
        let _ = tokio::fs::remove_file(&temp_dest_path).await;
        anyhow::bail!("[{}] Error flushing temp file: {}", report_key, e);
    }

    // Rename temp file to final destination
    if let Err(e) = tokio::fs::rename(&temp_dest_path, &dest_path).await {
        let _ = tokio::fs::remove_file(&temp_dest_path).await;
        anyhow::bail!("[{}] Error renaming temp file to final: {}", report_key, e);
    }
    log_crm_download_exchange(
        url,
        Some(status.as_u16()),
        request_started,
        downloaded,
        "success",
        None,
    )
    .await;
    info!(
        "[{}] Download complete: {} ({} bytes)",
        report_key, filename, downloaded
    );
    Ok(filename)
}

fn generate_candidate_filename(base: &str, index: usize) -> String {
    if index == 0 {
        base.to_string()
    } else if let Some(dot_pos) = base.rfind('.') {
        format!("{}_{}{}", &base[..dot_pos], index, &base[dot_pos..])
    } else {
        format!("{}_{}", base, index)
    }
}

async fn create_unique_temp_file(
    target_dir: &Path,
    raw_filename: &str,
) -> Result<(
    String,
    std::path::PathBuf,
    std::path::PathBuf,
    tokio::fs::File,
)> {
    for index in 0..1000 {
        let candidate_name = generate_candidate_filename(raw_filename, index);
        let dest_path = target_dir.join(&candidate_name);
        let temp_filename = format!("{}.tmp", candidate_name);
        let temp_dest_path = target_dir.join(&temp_filename);

        if tokio::fs::metadata(&dest_path).await.is_ok() {
            continue;
        }

        match tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_dest_path)
            .await
        {
            Ok(file) => {
                return Ok((candidate_name, temp_dest_path, dest_path, file));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                continue;
            }
            Err(e) => {
                return Err(e)
                    .with_context(|| format!("Failed to create temp file {:?}", temp_dest_path));
            }
        }
    }
    anyhow::bail!(
        "Failed to allocate a unique filename for {} after 1000 attempts",
        raw_filename
    );
}

/// Extract a human-readable filename from a URL, URL-decoding it and sanitizing to prevent path traversal.
fn extract_filename(url: &str) -> Result<String> {
    // Parse the URL path component
    let path = if let Some(qmark) = url.find('?') {
        &url[..qmark]
    } else {
        url
    };

    let filename = path.rsplit('/').next().unwrap_or("download.csv");

    let decoded = urlencoding::decode(filename)
        .with_context(|| format!("Failed to URL-decode filename: {}", filename))?;

    let name = decoded.to_string();

    // Sanitize: remove any path traversal attempts.
    // Replace Windows-style backslashes first, then use standard Path::file_name
    // to handle OS-specific edge cases safely.
    let safe_name = name.replace('\\', "/");

    // Some path parsers might see C:cmd.exe as a file C:cmd.exe on linux but drive letter on windows.
    // To be perfectly safe, split by ':' as well to remove any drive letters entirely if present.
    let no_drive = safe_name.rsplit(':').next().unwrap_or(&safe_name);

    let final_name = Path::new(no_drive)
        .file_name()
        .and_then(|f| f.to_str())
        .unwrap_or("download.csv");

    Ok(final_name.to_string())
}

/// Process a raw Base64 payload, decode it, validate it as CSV, and save it.
pub async fn process_base64_payload(
    payload: &str,
    report_key: &str,
    target_dir: &Path,
) -> Result<String> {
    info!(
        "[{}] Processing Base64 payload ({} chars)",
        report_key,
        payload.len()
    );
    let decode_start = SystemTime::now();

    // Clean up potential surrounding quotes or whitespace from json encoding
    let clean_payload = payload.trim().trim_matches('"');

    if clean_payload.is_empty() {
        anyhow::bail!("[{}] Payload is empty after cleaning", report_key);
    }

    let decoded = Base64Standard
        .decode(clean_payload)
        .with_context(|| format!("[{}] Failed to decode Base64 payload", report_key))?;

    if let Ok(duration) = decode_start.elapsed() {
        info!("[{}] Base64 decode completed in {:?}", report_key, duration);
    }

    // Check for BOM (Byte Order Mark) and remove it if present.
    // The UTF-8 BOM is EF BB BF.
    let utf8_content = if decoded.starts_with(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8(decoded[3..].to_vec())
    } else {
        String::from_utf8(decoded)
    }
    .with_context(|| format!("[{}] Decoded payload is not valid UTF-8", report_key))?;

    // Validate CSV and extract stats
    let mut row_count = 0;
    let mut column_count = 0;

    {
        let mut rdr = csv::ReaderBuilder::new()
            .has_headers(true) // assume at least headers exist
            .flexible(false)
            .from_reader(utf8_content.as_bytes());

        if let Ok(headers) = rdr.headers() {
            column_count = headers.len();
        }

        for result in rdr.records() {
            if let Err(e) = result {
                error!(
                    "[{}] CSV Validation error at row {}: {}",
                    report_key,
                    row_count + 1,
                    e
                );
                anyhow::bail!("[{}] Invalid CSV payload: {}", report_key, e);
            }
            row_count += 1;
        }
    }

    info!(
        "[{}] CSV Validated: {} rows, {} columns",
        report_key, row_count, column_count
    );

    // Ensure the directory exists
    tokio::fs::create_dir_all(target_dir)
        .await
        .with_context(|| format!("Failed to create download directory: {:?}", target_dir))?;

    // Create filename <report_key>_<timestamp>.csv
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();

    let filename = format!("{}_{}.csv", report_key, timestamp);
    let dest_path = target_dir.join(&filename);

    info!("[{}] Saving CSV to {:?}", report_key, dest_path);

    tokio::fs::write(&dest_path, utf8_content)
        .await
        .with_context(|| {
            format!(
                "[{}] Failed to write CSV file to {:?}",
                report_key, dest_path
            )
        })?;

    let metadata = tokio::fs::metadata(&dest_path).await?;
    info!(
        "[{}] Output file saved successfully. Size: {} bytes",
        report_key,
        metadata.len()
    );

    Ok(filename)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_filename() {
        let url = "https://crm.fakeeh.care/crm-files/reports/Ticket%20Report%202026.csv?X-Amz-Signature=abc123";
        let name = extract_filename(url).unwrap();
        assert_eq!(name, "Ticket Report 2026.csv");
    }

    #[test]
    fn test_extract_filename_no_query() {
        let url = "https://example.com/path/to/file.csv";
        let name = extract_filename(url).unwrap();
        assert_eq!(name, "file.csv");
    }

    #[test]
    fn test_extract_filename_path_traversal() {
        // Unix style
        let url = "https://example.com/path/to/%2e%2e%2fetc%2fpasswd";
        assert_eq!(extract_filename(url).unwrap(), "passwd");

        // Windows style
        let url = "https://example.com/path/to/%2e%2e%5c%2e%2e%5ccmd.exe";
        assert_eq!(extract_filename(url).unwrap(), "cmd.exe");

        // Absolute path Windows
        let url = "https://example.com/path/to/C%3A%5CWindows%5CSystem32%5Ccmd.exe";
        assert_eq!(extract_filename(url).unwrap(), "cmd.exe");

        // Drive letter edge case
        let url = "https://example.com/path/to/C%3Acmd.exe";
        assert_eq!(extract_filename(url).unwrap(), "cmd.exe");

        // Edge case: just dot
        let url = "https://example.com/path/to/%2e";
        assert_eq!(extract_filename(url).unwrap(), "download.csv");

        // Edge case: just double dot
        let url = "https://example.com/path/to/%2e%2e";
        assert_eq!(extract_filename(url).unwrap(), "download.csv");
    }

    #[tokio::test]
    async fn test_process_base64_payload_success() {
        let temp_dir = tempfile::tempdir().unwrap();
        let target_dir = temp_dir.path();

        let csv_data = "id,name\n1,Jules\n2,Smith\n";
        let base64_payload = Base64Standard.encode(csv_data.as_bytes());

        let result = process_base64_payload(&base64_payload, "test_report", target_dir).await;
        assert!(result.is_ok());

        let filename = result.unwrap();
        assert!(filename.starts_with("test_report_"));
        assert!(filename.ends_with(".csv"));

        let file_path = target_dir.join(filename);
        assert!(file_path.exists());

        let content = std::fs::read_to_string(file_path).unwrap();
        assert_eq!(content, csv_data);
    }

    #[tokio::test]
    async fn test_process_base64_payload_bom_removal() {
        let temp_dir = tempfile::tempdir().unwrap();
        let target_dir = temp_dir.path();

        let mut csv_bytes = vec![0xEF, 0xBB, 0xBF]; // UTF-8 BOM
        csv_bytes.extend_from_slice(b"id,name\n1,Jules\n2,Smith\n");
        let base64_payload = Base64Standard.encode(&csv_bytes);

        let result = process_base64_payload(&base64_payload, "bom_report", target_dir).await;
        assert!(result.is_ok());

        let file_path = target_dir.join(result.unwrap());
        let content_bytes = std::fs::read(file_path).unwrap();

        // BOM should be stripped in the final output
        assert!(!content_bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
        assert_eq!(
            String::from_utf8(content_bytes).unwrap(),
            "id,name\n1,Jules\n2,Smith\n"
        );
    }

    #[tokio::test]
    async fn test_process_base64_payload_empty_and_invalid() {
        let temp_dir = tempfile::tempdir().unwrap();
        let target_dir = temp_dir.path();

        // Empty
        let res = process_base64_payload("", "empty_rep", target_dir).await;
        assert!(res.is_err());
        assert!(res.unwrap_err().to_string().contains("Payload is empty"));

        // Invalid Base64
        let res = process_base64_payload("!@#$%", "invalid_rep", target_dir).await;
        assert!(res.is_err());
        assert!(res
            .unwrap_err()
            .to_string()
            .contains("Failed to decode Base64"));
    }

    #[tokio::test]
    async fn test_process_base64_payload_strict_csv_validation() {
        let temp_dir = tempfile::tempdir().unwrap();
        let target_dir = temp_dir.path();

        // Malformed CSV data: varying column lengths
        // Row 1: 3 columns
        // Row 2: 2 columns -> this should trigger a validation error with .flexible(false)
        let malformed_csv = "col1,col2,col3\nval1,val2\n";
        let base64_payload = Base64Standard.encode(malformed_csv.as_bytes());

        let result = process_base64_payload(&base64_payload, "strict_csv_rep", target_dir).await;
        assert!(result.is_err());
        let err_msg = result.unwrap_err().to_string();
        assert!(err_msg.contains("Invalid CSV payload"));
    }

    #[tokio::test]
    async fn test_create_unique_temp_file_collisions() {
        let temp_dir = tempfile::tempdir().unwrap();
        let target_dir = temp_dir.path();
        let raw_name = "ticket_report_1788814899432.csv";

        // Create first file
        let (name1, tmp_path1, dest_path1, file1) =
            create_unique_temp_file(target_dir, raw_name).await.unwrap();
        assert_eq!(name1, "ticket_report_1788814899432.csv");
        drop(file1);
        tokio::fs::rename(&tmp_path1, &dest_path1).await.unwrap();

        // Create second file with identical raw name - should get collision suffix _1
        let (name2, tmp_path2, dest_path2, file2) =
            create_unique_temp_file(target_dir, raw_name).await.unwrap();
        assert_eq!(name2, "ticket_report_1788814899432_1.csv");
        drop(file2);
        tokio::fs::rename(&tmp_path2, &dest_path2).await.unwrap();

        // Create third file - should get collision suffix _2
        let (name3, _tmp_path3, _dest_path3, file3) =
            create_unique_temp_file(target_dir, raw_name).await.unwrap();
        assert_eq!(name3, "ticket_report_1788814899432_2.csv");
        drop(file3);

        assert!(name1.starts_with("ticket_report_"));
        assert!(name2.starts_with("ticket_report_"));
        assert!(name3.starts_with("ticket_report_"));
        assert!(name1.ends_with(".csv"));
        assert!(name2.ends_with(".csv"));
        assert!(name3.ends_with(".csv"));
    }
}
