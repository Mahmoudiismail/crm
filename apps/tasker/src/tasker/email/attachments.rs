use crate::tasker::email::message::TicketRow;
use anyhow::Result;
use rust_xlsxwriter::Workbook;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static NEXT_ARTIFACT_ID: AtomicU64 = AtomicU64::new(0);
fn is_xlsx_internal_column(header: &str) -> bool {
    matches!(
        header.trim().to_ascii_lowercase().as_str(),
        "position" | "is exception"
    )
}

fn is_hidden_ticket_output_column(header: &str) -> bool {
    matches!(
        header.trim().to_ascii_lowercase().as_str(),
        "ticket id"
            | "id"
            | "assignee"
            | "assigned_user.cognito_username"
            | "assigned_user.email"
            | "assigned_user.ad_username"
            | "due date"
            | "due_date"
            | "sla tat"
            | "custom_sla_tat_date"
            | "follow up"
            | "follow_up_date"
            | "position"
    )
}

/// Build a per-process unique path for a generated email artifact.
pub fn unique_email_artifact_path(bucket_name: &str, suffix: &str) -> PathBuf {
    let safe_name = bucket_name.replace(|c: char| !c.is_ascii_alphanumeric(), "_");
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    let sequence = NEXT_ARTIFACT_ID.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "{safe_name}_{}_{}_{}.{}",
        std::process::id(),
        timestamp,
        sequence,
        suffix.trim_start_matches('.')
    ))
}

#[allow(clippy::too_many_arguments)]
pub fn generate_ticket_attachment(
    bucket_name: &str,
    rows: &[TicketRow],
    headers: &csv::StringRecord,
    is_exception_idx: Option<usize>,
    position_idx: Option<usize>,
    skip_team_idx: Option<usize>,
    month_idx: Option<usize>,
    save_as_csv: bool,
) -> Result<PathBuf> {
    if save_as_csv {
        let csv_path = unique_email_artifact_path(bucket_name, "open_tickets.csv");
        let mut f = std::fs::File::create(&csv_path)?;
        f.write_all(b"\xEF\xBB\xBF")?;
        let mut wtr = csv::WriterBuilder::new().from_writer(f);
        let mut header_rec = vec![];
        for (i, h) in headers.iter().enumerate() {
            if is_exception_idx == Some(i)
                || position_idx == Some(i)
                || skip_team_idx == Some(i)
                || month_idx == Some(i)
                || is_hidden_ticket_output_column(h)
            {
                continue;
            }
            header_rec.push(h.to_string());
        }
        wtr.write_record(&header_rec)?;

        for row in rows.iter() {
            if row.status.eq_ignore_ascii_case("closed") {
                continue;
            }
            let mut data_rec = vec![];
            for (c_idx, field) in row.original_row.iter().enumerate() {
                if is_exception_idx == Some(c_idx)
                    || position_idx == Some(c_idx)
                    || skip_team_idx == Some(c_idx)
                    || month_idx == Some(c_idx)
                    || headers
                        .get(c_idx)
                        .is_some_and(is_hidden_ticket_output_column)
                {
                    continue;
                }
                data_rec.push(field.to_string());
            }
            wtr.write_record(&data_rec)?;
        }
        wtr.flush()?;
        Ok(csv_path)
    } else {
        let xlsx_path = unique_email_artifact_path(bucket_name, "open_tickets.xlsx");
        let mut workbook = Workbook::new();
        let worksheet = workbook.add_worksheet();

        let mut out_col_idx = 0;
        for (i, h) in headers.iter().enumerate() {
            if is_xlsx_internal_column(h) {
                continue;
            }
            worksheet.write_string(0, out_col_idx, h)?;
            out_col_idx += 1;
        }

        let mut write_r_idx = 1;
        for row in rows.iter() {
            if row.status.eq_ignore_ascii_case("closed") {
                continue;
            }
            let mut out_c_idx = 0;
            for (c_idx, field) in row.original_row.iter().enumerate() {
                if headers
                    .get(c_idx)
                    .is_some_and(is_xlsx_internal_column)
                {
                    continue;
                }
                worksheet.write_string(write_r_idx as u32, out_c_idx, field)?;
                out_c_idx += 1;
            }
            write_r_idx += 1;
        }
        workbook.save(&xlsx_path)?;
        Ok(xlsx_path)
    }
}

#[cfg(test)]
mod tests {
    use super::{generate_ticket_attachment, unique_email_artifact_path};
    use crate::tasker::email::message::TicketRow;
    use calamine::Reader;
    use csv::StringRecord;

    fn sample_ticket() -> (StringRecord, TicketRow) {
        let headers = StringRecord::from(vec![
            "Ticket Id",
            "Assignee",
            "Ticket Type",
            "Due Date",
            "SLA TAT",
            "Follow Up",
            "Position",
            "Team",
            "Month",
            "Is Exception",
        ]);
        let row = StringRecord::from(vec![
            "T-1",
            "agent@example.test",
            "Inquiry",
            "2026-12-10",
            "2h",
            "Call",
            "Position A",
            "Admissions",
            "Dec-2026",
            "No",
        ]);
        let ticket = TicketRow {
            original_row: row,
            ticket_id: "T-1".to_string(),
            assignee: "agent@example.test".to_string(),
            ticket_type: "Inquiry".to_string(),
            ticket_subtype: "General".to_string(),
            ticket_category: "Other".to_string(),
            status: "Open".to_string(),
            branch: "Main".to_string(),
            team: "Admissions".to_string(),
            created_at_dt: None,
        };
        (headers, ticket)
    }

    #[test]
    fn ticket_attachments_hide_internal_columns_in_csv_and_xlsx() {
        let (headers, ticket) = sample_ticket();

        let csv_path = generate_ticket_attachment(
            "Test",
            std::slice::from_ref(&ticket),
            &headers,
            Some(9),
            Some(6),
            None,
            Some(8),
            true,
        )
        .unwrap();
        let mut reader =
            crate::utils::build_csv_reader_from_reader(std::fs::File::open(&csv_path).unwrap());
        let csv_headers = reader.headers().unwrap().clone();
        assert_eq!(
            csv_headers.iter().collect::<Vec<_>>(),
            vec!["Ticket Type", "Team"]
        );
        let csv_row = reader.records().next().unwrap().unwrap();
        assert_eq!(
            csv_row.iter().collect::<Vec<_>>(),
            vec!["Inquiry", "Admissions"]
        );
        std::fs::remove_file(csv_path).unwrap();

        let mut closed_ticket = ticket.clone();
        closed_ticket.status = "Closed".to_string();
        let xlsx_path = generate_ticket_attachment(
            "Test",
            &[ticket, closed_ticket],
            &headers,
            Some(9),
            Some(6),
            None,
            Some(8),
            false,
        )
        .unwrap();
        let mut workbook = calamine::open_workbook_auto(&xlsx_path).unwrap();
        let sheet = workbook.worksheet_range_at(0).unwrap().unwrap();
        let xlsx_headers = sheet
            .rows()
            .next()
            .unwrap()
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        assert_eq!(
            xlsx_headers,
            vec![
                "Ticket Id",
                "Assignee",
                "Ticket Type",
                "Due Date",
                "SLA TAT",
                "Follow Up",
                "Team",
                "Month",
            ]
        );
        let xlsx_row = sheet
            .rows()
            .nth(1)
            .unwrap()
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        assert_eq!(
            xlsx_row,
            vec![
                "T-1",
                "agent@example.test",
                "Inquiry",
                "2026-12-10",
                "2h",
                "Call",
                "Admissions",
                "Dec-2026",
            ]
        );
        assert_eq!(sheet.rows().count(), 2, "Closed tickets must be excluded");
        std::fs::remove_file(xlsx_path).unwrap();
    }

    #[test]
    fn generated_artifact_paths_are_unique() {
        let first = unique_email_artifact_path("Call Center", "email.html");
        let second = unique_email_artifact_path("Call Center", "email.html");
        assert_ne!(first, second);
        assert!(first
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with("email.html")));
        assert!(second
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with("email.html")));
    }
}
