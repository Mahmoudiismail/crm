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
    persist_csv_replacement(output_file_path, &output)?;
    Ok(())
}

/// Shape GUI ticket output before email generation.
/// Tasker-only Position and Is Exception fields remain temporarily available for grouping;
/// the caller removes them after email attachments have been generated.
pub fn project_gui_ticket_report_columns(output_file_path: &Path) -> Result<()> {
    const HEADERS: &[&str] = &[
        "Ticket Id",
        "Contact Name",
        "UHID",
        "Phone No",
        "Alternate Phone No",
        "Email",
        "Gender",
        "Age",
        "Ticket Type",
        "Ticket Sub-Type",
        "Ticket Category",
        "Branch",
        "Source",
        "Priority",
        "Status",
        "Reason",
        "Assignee",
        "Follow-up Date&Time",
        "Due Date",
        "Created At",
        "Created By",
        "Updated On",
        "Description",
        "Remarks",
        "Department",
        "Doctor",
        "Outcome",
        "CF Doctor Name",
        "CF Doctor Speciality",
        "CF Reason",
        "Team",
        "Month",
        "Position",
        "Is Exception",
    ];

    let file = File::open(output_file_path)?;
    let mut reader = crate::utils::build_csv_reader_from_reader(file);
    let source_headers = reader.headers()?.clone();
    let indexes = HEADERS
        .iter()
        .map(|header| {
            let aliases: &[&str] = match *header {
                "Ticket Id" => &["Display ID", "display_id", "Ticket Id"],
                "Contact Name" => &["Patient", "contact.name", "Contact Name"],
                "UHID" => &["UHID", "contact.uhid"],
                "Phone No" => &["Phone", "contact.phone", "Phone No"],
                "Alternate Phone No" => &[
                    "Alternate Phone No",
                    "contact.alternate_phone",
                    "contact.alternate_phone_number",
                ],
                "Email" => &["Email", "contact.email"],
                "Gender" => &["contact.gender.name", "Gender", "contact.gender"],
                "Age" => &["Age", "contact.age"],
                "Ticket Type" => &["Ticket Type", "type.name", "type_name"],
                "Ticket Sub-Type" => &["Ticket Sub-Type", "sub_type.name", "sub_type_name"],
                "Ticket Category" => &["Ticket Category", "category.name", "category_name"],
                "Branch" => &["Branch Name", "branch.name", "Branch", "branch.code"],
                "Source" => &["event.event_source.name", "Source", "source.name"],
                "Priority" => &["Priority", "priority.name"],
                "Status" => &["Status", "status.name", "status_name"],
                "Reason" => &["Reason", "reason.name", "reason"],
                "Assignee" => &["Agent", "assigned_user.name", "Assignee"],
                "Follow-up Date&Time" => &["Follow Up", "follow_up_date", "Follow-up Date&Time"],
                "Due Date" => &["Due Date", "due_date"],
                "Created At" => &["Created At", "created_at", "Created On", "created_on"],
                "Created By" => &["Created By", "created_by.name"],
                "Updated On" => &["Updated On", "updated_at"],
                "Description" => &["Description", "description"],
                "Remarks" => &["Remarks", "remarks"],
                "Department" => &["Department", "department.name"],
                "Doctor" => &["doctor_name", "Doctor", "doctor.name"],
                "Outcome" => &["event.outcome.name", "Outcome", "outcome.name"],
                "CF Doctor Name" => &[
                    "CF Doctor Name",
                    "custom_fields.CF Doctor Name",
                    "custom_fields.doctor_name",
                ],
                "CF Doctor Speciality" => &[
                    "CF Doctor Speciality",
                    "custom_fields.CF Doctor Speciality",
                    "custom_fields.doctor_speciality",
                ],
                "CF Reason" => &[
                    "custom_fields.remark_reason_name",
                    "CF Reason",
                    "custom_fields.CF Reason",
                    "custom_fields.reason",
                ],
                "Team" => &["Team", "team", "assigned_team.name"],
                "Month" => &["Month"],
                "Position" => &["Position"],
                "Is Exception" => &["Is Exception"],
                _ => &[],
            };
            if *header == "Month" {
                (0..source_headers.len())
                    .rev()
                    .find(|&index| {
                        source_headers
                            .get(index)
                            .is_some_and(|source| source.trim().eq_ignore_ascii_case("Month"))
                    })
                    .into_iter()
                    .collect::<Vec<_>>()
            } else {
                aliases
                    .iter()
                    .filter_map(|alias| {
                        source_headers
                            .iter()
                            .position(|source| source.trim().eq_ignore_ascii_case(alias))
                    })
                    .collect::<Vec<_>>()
            }
        })
        .collect::<Vec<_>>();

    let contact_first = source_headers
        .iter()
        .position(|h| h.trim().eq_ignore_ascii_case("contact.first_name"));
    let contact_last = source_headers
        .iter()
        .position(|h| h.trim().eq_ignore_ascii_case("contact.last_name"));
    let assignee_first = source_headers
        .iter()
        .position(|h| h.trim().eq_ignore_ascii_case("assigned_user.first_name"));
    let assignee_last = source_headers
        .iter()
        .position(|h| h.trim().eq_ignore_ascii_case("assigned_user.last_name"));
    let created_by_first = source_headers
        .iter()
        .position(|h| h.trim().eq_ignore_ascii_case("created_by.first_name"));
    let created_by_last = source_headers
        .iter()
        .position(|h| h.trim().eq_ignore_ascii_case("created_by.last_name"));

    let mut output = Vec::new();
    output.extend_from_slice(b"\xEF\xBB\xBF");
    {
        let mut writer = WriterBuilder::new().from_writer(&mut output);
        writer.write_record(HEADERS)?;
        for result in reader.records() {
            let row = result?;
            let mut projected = Vec::with_capacity(HEADERS.len());
            for (i, header) in HEADERS.iter().enumerate() {
                let mut value = indexes[i]
                    .iter()
                    .find_map(|index| {
                        row.get(*index)
                            .map(str::trim)
                            .filter(|value| !value.is_empty())
                    })
                    .unwrap_or("")
                    .to_string();
                if value.is_empty() {
                    let (first, last) = match *header {
                        "Contact Name" => (contact_first, contact_last),
                        "Assignee" => (assignee_first, assignee_last),
                        "Created By" => (created_by_first, created_by_last),
                        _ => (None, None),
                    };
                    if first.is_some() || last.is_some() {
                        value = format!(
                            "{} {}",
                            first.and_then(|index| row.get(index)).unwrap_or("").trim(),
                            last.and_then(|index| row.get(index)).unwrap_or("").trim()
                        )
                        .trim()
                        .to_string();
                    }
                }
                if *header == "Phone No" {
                    value = value.trim().to_string();
                    if let Some(local) = value.strip_prefix("+966") {
                        value = local.trim().to_string();
                    }
                }
                projected.push(value);
            }
            writer.write_record(&projected)?;
        }
        writer.flush()?;
    }
    drop(reader);
    persist_csv_replacement(output_file_path, &output)?;
    Ok(())
}

fn persist_csv_replacement(output_file_path: &Path, contents: &[u8]) -> Result<()> {
    let parent = output_file_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temp_file = tempfile::NamedTempFile::new_in(parent)?;
    temp_file.write_all(contents)?;
    temp_file.flush()?;
    temp_file.as_file().sync_all()?;

    #[cfg(windows)]
    {
        // NamedTempFile::persist cannot replace an existing destination on Windows.
        // Move the original aside first and restore it if the new file cannot be installed.
        let backup_file = tempfile::NamedTempFile::new_in(parent)?;
        let backup_path = backup_file.path().to_path_buf();
        drop(backup_file);
        std::fs::rename(output_file_path, &backup_path)?;

        match temp_file.persist(output_file_path) {
            Ok(_) => {
                if let Err(error) = std::fs::remove_file(&backup_path) {
                    tracing::warn!(
                        "Could not remove temporary report backup {:?}: {}",
                        backup_path,
                        error
                    );
                }
                Ok(())
            }
            Err(error) => {
                if let Err(restore_error) = std::fs::rename(&backup_path, output_file_path) {
                    anyhow::bail!(
                        "Failed to replace report {:?}: {}; restoring the previous report also failed: {}",
                        output_file_path,
                        error.error,
                        restore_error
                    );
                }
                Err(error.error.into())
            }
        }
    }

    #[cfg(not(windows))]
    {
        temp_file
            .persist(output_file_path)
            .map(|_| ())
            .map_err(|error| error.error.into())
    }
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
    use super::{project_gui_ticket_report_columns, remove_columns_from_csv};

    #[test]
    fn gui_ticket_report_maps_nested_crm_fields_and_keeps_team_month() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gui-final.csv");
        std::fs::write(
            &path,
            concat!(
                "Ticket Id,Display ID,Patient,Phone,Ticket Type,Ticket Sub-Type,Ticket Category,",
                "Branch,Branch Name,branch_id,Source,source.name,event.event_source.name,Priority,Status,",
                "Agent,Follow Up,Due Date,Created At,Created By,Description,Remarks,Department,department.name,",
                "updated_at,contact.gender,contact.gender.name,contact.age,contact.birth_year,doctor_name,doctor.name,",
                "event.outcome.name,outcome.name,custom_fields.remark_reason_name,custom_fields.reason,",
                "month,Team,Month,CRM Extra Field\n",
                "UUID-1,104891,Khaled Elqarny,+966 532424251,Request,Request - General,Incomplete Reservation,",
                ",DSFMC-Nuzha,branch-uuid,, ,incoming_call,medium,closed,Neamaallah Youssaf Mohamed,,",
                "2026-06-08T04:04:59Z,2026-06-01T04:04:59Z,Nouran Mahmoud,, , ,OPD,",
                "2026-10-16T13:26:00Z,,female,,1961,Dr Example,,resolved,,remark reason,,",
                "raw-month,Call Center,Dec-2026,remove-me\n"
            ),
        )
        .unwrap();

        project_gui_ticket_report_columns(&path).unwrap();

        let mut reader =
            crate::utils::build_csv_reader_from_reader(std::fs::File::open(&path).unwrap());
        let headers = reader.headers().unwrap().clone();
        assert_eq!(headers.len(), 34);
        assert!(!headers.iter().any(|header| header == "CRM Extra Field"));
        assert_eq!(headers.get(0), Some("Ticket Id"));
        assert_eq!(headers.get(1), Some("Contact Name"));
        assert_eq!(headers.get(21), Some("Updated On"));
        assert_eq!(headers.get(27), Some("CF Doctor Name"));
        assert_eq!(headers.get(30), Some("Team"));
        assert_eq!(headers.get(31), Some("Month"));
        assert_eq!(headers.get(32), Some("Position"));
        assert_eq!(headers.get(33), Some("Is Exception"));

        let row = reader.records().next().unwrap().unwrap();
        assert_eq!(row.get(0), Some("104891"));
        assert_eq!(row.get(1), Some("Khaled Elqarny"));
        assert_eq!(row.get(3), Some("532424251"));
        assert_eq!(row.get(6), Some("female"));
        assert_eq!(row.get(7), Some(""));
        assert_eq!(row.get(11), Some("DSFMC-Nuzha"));
        assert_eq!(row.get(12), Some("incoming_call"));
        assert_eq!(row.get(21), Some("2026-10-16T13:26:00Z"));
        assert_eq!(row.get(24), Some("OPD"));
        assert_eq!(row.get(25), Some("Dr Example"));
        assert_eq!(row.get(26), Some("resolved"));
        assert_eq!(row.get(27), Some(""));
        assert_eq!(row.get(29), Some("remark reason"));
        assert_eq!(row.get(30), Some("Call Center"));
        assert_eq!(row.get(31), Some("Dec-2026"));
        assert_eq!(row.get(32), Some(""));
        assert_eq!(row.get(33), Some(""));
        assert_eq!(
            row.get(4),
            Some(""),
            "missing source columns must be emitted as blank report columns"
        );
        assert_eq!(row.len(), 34);
    }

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
