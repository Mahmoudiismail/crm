use anyhow::Result;
use csv::WriterBuilder;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use tracing::{info, trace};

/// Remove report-only columns after all internal processing and email generation is complete.
pub fn remove_columns_from_csv(output_file_path: &Path, excluded_headers: &[&str]) -> Result<()> {
    let file = File::open(output_file_path)?;
    let mut reader = crate::utils::build_csv_reader_from_reader(file);
    let headers = reader.headers()?.clone();
    let excluded = excluded_headers
        .iter()
        .map(|header| header.trim().to_ascii_lowercase())
        .collect::<std::collections::HashSet<_>>();
    let retained = headers
        .iter()
        .enumerate()
        .filter_map(|(index, header)| {
            (!excluded.contains(&header.trim().to_ascii_lowercase())).then_some(index)
        })
        .collect::<Vec<_>>();

    let mut output = Vec::new();
    output.extend_from_slice(b"\xEF\xBB\xBF");
    {
        let mut writer = WriterBuilder::new().from_writer(&mut output);
        writer.write_record(retained.iter().filter_map(|index| headers.get(*index)))?;
        for result in reader.records() {
            let record = result?;
            writer.write_record(retained.iter().filter_map(|index| record.get(*index)))?;
        }
        writer.flush()?;
    }

    // Windows does not allow replacing a file while its reader handle is still open.
    drop(reader);
    let content = String::from_utf8(output)
        .map_err(|error| anyhow::anyhow!("Report CSV is not valid UTF-8: {error}"))?;
    crm_tool::utils::atomic_write(output_file_path, &content)?;
    Ok(())
}

pub fn write_processed_records(
    output_file_path: &Path,
    headers: Option<csv::StringRecord>,
    records: &[(String, csv::StringRecord)],
    total_deduped_rows: usize,
    total_filtered_rows: usize,
) -> Result<Option<PathBuf>> {
    info!(
        "Processing ticket files and writing to output: {}",
        output_file_path.display()
    );

    let mut f = File::create(output_file_path)?;
    // Write BOM
    f.write_all(b"\xEF\xBB\xBF")?;

    let mut output_writer = WriterBuilder::new().from_writer(f);

    // Write Headers
    if let Some(h) = headers {
        output_writer.write_record(&h)?;
    }

    info!(
        "Writing {} joined records to output file (deduped: {}, filtered: {}).",
        records.len(),
        total_deduped_rows,
        total_filtered_rows
    );

    for (_, record) in records {
        output_writer.write_record(record)?;
    }

    trace!("Flushing output writer...");
    output_writer.flush()?;

    info!(
        "CSV generation completed successfully. Output written to {}",
        output_file_path.display()
    );

    Ok(Some(output_file_path.to_path_buf()))
}

#[cfg(test)]
mod tests {
    use super::remove_columns_from_csv;

    #[test]
    fn final_ticket_csv_hides_internal_columns_and_preserves_operational_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("final.csv");
        std::fs::write(
            &path,
            "Ticket Id,Assignee,Ticket Type,Branch,Due Date,SLA TAT,Follow Up,Status\nT1,agent,Inquiry,Main,2026-12-10,2h,call,Open\n",
        )
        .unwrap();

        remove_columns_from_csv(
            &path,
            &["Ticket Id", "Assignee", "Due Date", "SLA TAT", "Follow Up"],
        )
        .unwrap();

        let mut reader =
            crate::utils::build_csv_reader_from_reader(std::fs::File::open(&path).unwrap());
        let headers = reader.headers().unwrap().clone();
        assert_eq!(
            headers.iter().collect::<Vec<_>>(),
            vec!["Ticket Type", "Branch", "Status"]
        );
        let row = reader.records().next().unwrap().unwrap();
        assert_eq!(
            row.iter().collect::<Vec<_>>(),
            vec!["Inquiry", "Main", "Open"]
        );
    }
}
