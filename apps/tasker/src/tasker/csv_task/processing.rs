use crate::tasker::csv_task::models::{CsvAnalysisParams, UserInfo};
use crate::tasker::csv_task::parse_created_at;
use crate::tasker::csv_task::parse_start_date;
use crate::tasker::csv_task::reader::TicketCsvReader;
use csv::StringRecord;
use std::collections::{HashMap, HashSet};
use tracing::info;

#[derive(Debug)]
pub struct ProcessResult {
    pub records: Vec<(String, StringRecord)>,
    pub headers: Option<StringRecord>,
    pub total_filtered_rows: usize,
    pub total_deduped_rows: usize,
    pub is_gui_export: bool,
}

fn find_header_index(headers: &StringRecord, aliases: &[&str]) -> Option<usize> {
    aliases.iter().find_map(|alias| {
        headers
            .iter()
            .position(|header| header.trim().eq_ignore_ascii_case(alias))
    })
}

fn rename_header(headers: &mut StringRecord, source: &str, target: &str) {
    let mut renamed = StringRecord::new();
    for header in headers.iter() {
        renamed.push_field(if header.trim().eq_ignore_ascii_case(source) {
            target
        } else {
            header
        });
    }
    *headers = renamed;
}

fn normalized_headers(headers: &StringRecord, is_gui_export: bool) -> StringRecord {
    let mut normalized = headers.clone();
    if is_gui_export {
        let has_explicit_team_column = headers
            .iter()
            .any(|header| header.trim().eq_ignore_ascii_case("Team"));
        rename_header(&mut normalized, "id", "Ticket Id");
        rename_header(
            &mut normalized,
            "assigned_user.cognito_username",
            "Assignee",
        );
        rename_header(&mut normalized, "type.name", "Ticket Type");
        rename_header(&mut normalized, "sub_type.name", "Ticket Sub-Type");
        rename_header(&mut normalized, "category.name", "Ticket Category");
        rename_header(&mut normalized, "branch.code", "Branch");
        rename_header(&mut normalized, "created_at", "Created At");
        rename_header(&mut normalized, "created_on", "Created At");
        rename_header(&mut normalized, "Created On", "Created At");
        rename_header(&mut normalized, "branch.name", "Branch Name");
        rename_header(&mut normalized, "status.name", "Status");
        if !has_explicit_team_column {
            rename_header(&mut normalized, "assigned_team.name", "Team");
        }
    }
    normalized
}

pub fn process_files(
    target_files: Vec<std::path::PathBuf>,
    params: &CsvAnalysisParams<'_>,
    assignee_map: &HashMap<String, UserInfo>,
    assignment_map: &HashMap<(String, String, String), String>,
) -> anyhow::Result<ProcessResult> {
    let mut all_records = Vec::new();
    let mut total_filtered_rows = 0;
    let mut total_deduped_rows = 0;
    let mut seen_tickets = HashSet::new();
    let has_gui_export = target_files.iter().any(|path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("ticket_report_gui_"))
    });

    // Build a stable union of every source schema before processing records.
    // Files may contain different columns or column orders; every output row
    // must use this same header order.
    let mut source_headers = StringRecord::new();
    for file_path in &target_files {
        let reader = match TicketCsvReader::new(file_path)? {
            Some(reader) => reader,
            None => continue,
        };
        let is_gui_export = file_path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("ticket_report_gui_"));
        let normalized = normalized_headers(&reader.headers, is_gui_export);
        for header in normalized.iter() {
            if !source_headers
                .iter()
                .any(|existing| existing.trim().eq_ignore_ascii_case(header.trim()))
            {
                source_headers.push_field(header);
            }
        }
    }

    if has_gui_export
        && !source_headers
            .iter()
            .any(|header| header.trim().eq_ignore_ascii_case("Team"))
    {
        source_headers.push_field("Team");
    }

    let mut output_headers = source_headers.clone();
    output_headers.push_field("Position");
    if !has_gui_export {
        output_headers.push_field("team");
    }
    output_headers.push_field("Is Exception");
    output_headers.push_field("Month");
    let source_column_count = source_headers.len();
    let out_headers = Some(output_headers);

    let exclude_branches: HashSet<String> = params
        .exclude_branches
        .iter()
        .map(|s| s.trim().to_lowercase())
        .collect();
    let exclude_categories: HashSet<String> = params
        .exclude_categories
        .iter()
        .map(|s| s.trim().to_lowercase())
        .collect();

    let parsed_start_date = params.start_date.and_then(parse_created_at);
    let filter_start_date_dt = params.start_date.and_then(parse_start_date);

    for file_path in target_files {
        info!("Processing file: {}", file_path.display());
        let mut ticket_reader = match TicketCsvReader::new(&file_path)? {
            Some(r) => r,
            None => continue,
        };
        let headers: csv::StringRecord = ticket_reader.headers.clone();
        let is_gui_export = file_path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("ticket_report_gui_"));

        let normalized = normalized_headers(&headers, is_gui_export);

        let assignee_idx = find_header_index(
            &headers,
            &[
                "Assignee",
                "assigned_user.cognito_username",
                "assigned_user.email",
                "assigned_user.ad_username",
            ],
        );
        let type_idx = find_header_index(&headers, &["Ticket Type", "type.name", "type_name"]);
        let subtype_idx = find_header_index(
            &headers,
            &["Ticket Sub-Type", "sub_type.name", "sub_type_name"],
        );
        let cat_idx = find_header_index(
            &headers,
            &["Ticket Category", "category.name", "category_name"],
        );
        let ticket_id_idx =
            find_header_index(&headers, &["Display ID", "display_id", "Ticket Id", "id"]);
        let branch_idx = find_header_index(
            &headers,
            &["Branch", "branch.code", "branch.name", "branch_id"],
        );
        let created_at_idx = find_header_index(
            &headers,
            &[
                "Created At",
                "created_at",
                "Created On",
                "created_on",
                "Creation Date",
            ],
        );
        let team_idx = find_header_index(&headers, &["Team", "assigned_team.name"]);
        let assigned_team_idx = headers
            .iter()
            .position(|header| header.trim().eq_ignore_ascii_case("assigned_team.name"));
        if ticket_id_idx.is_none() {
            anyhow::bail!(
                "CSV file '{}' is missing required ticket identifier column ('Ticket Id' or raw API 'id')",
                file_path.display()
            );
        }

        let mut new_record = StringRecord::new();
        for result in ticket_reader.records() {
            let mut record: csv::StringRecord = result?;
            let mut is_exception_val = "No";
            let gui_team_value = team_idx
                .and_then(|index| record.get(index))
                .map(str::trim)
                .filter(|team| !team.is_empty())
                .or_else(|| {
                    assigned_team_idx
                        .and_then(|index| record.get(index))
                        .map(str::trim)
                        .filter(|team| !team.is_empty())
                });
            let gui_team_is_set = is_gui_export && gui_team_value.is_some();

            let mut month_val = String::new();
            if let Some(created_idx) = created_at_idx {
                let created_val = record.get(created_idx).unwrap_or("").trim();
                if let Some(dt) = parse_created_at(created_val) {
                    month_val = dt.format("%b-%Y").to_string();
                }
            }

            if !gui_team_is_set {
                if let Some(start_dt) = parsed_start_date {
                    if let Some(created_idx) = created_at_idx {
                        let created_val = record.get(created_idx).unwrap_or("").trim();
                        if let Some(dt) = parse_created_at(created_val) {
                            if dt < start_dt {
                                total_filtered_rows += 1;
                                continue;
                            }
                        }
                    }
                }
            }

            new_record.clear();
            for (i, field) in record.iter().enumerate() {
                if gui_team_is_set && Some(i) == team_idx {
                    new_record.push_field(gui_team_value.unwrap_or(field));
                } else if gui_team_is_set {
                    new_record.push_field(field);
                } else if Some(i) == assignee_idx {
                    new_record.push_field(field.trim());
                } else if Some(i) == type_idx || Some(i) == subtype_idx || Some(i) == cat_idx {
                    if field.contains('_') {
                        new_record.push_field(&field.replace('_', " "));
                    } else {
                        new_record.push_field(field);
                    }
                } else {
                    new_record.push_field(field);
                }
            }

            std::mem::swap(&mut record, &mut new_record);

            let ticket_id_val = ticket_id_idx.and_then(|idx| record.get(idx)).unwrap_or("");
            let ticket_id_val_owned = ticket_id_val.to_string();

            let branch_val = branch_idx
                .and_then(|idx| record.get(idx))
                .unwrap_or("")
                .trim()
                .to_lowercase();

            let t_type = type_idx
                .and_then(|idx| record.get(idx))
                .unwrap_or("")
                .to_uppercase();
            let t_subtype = subtype_idx
                .and_then(|idx| record.get(idx))
                .unwrap_or("")
                .to_uppercase();
            let t_cat = cat_idx
                .and_then(|idx| record.get(idx))
                .unwrap_or("")
                .to_uppercase();
            let assignee = assignee_idx
                .and_then(|idx| record.get(idx))
                .unwrap_or("")
                .to_uppercase();

            let team2 = assignment_map.get(&(t_cat, t_type, t_subtype)).cloned();

            let (position, mut team) = if gui_team_is_set {
                let value = team_idx
                    .and_then(|index| record.get(index))
                    .unwrap_or("")
                    .trim()
                    .to_string();
                (None, Some(value))
            } else if let Some(user_info) = assignee_map.get(&assignee) {
                let pos = if user_info.positions.is_empty() {
                    None
                } else if let Some(t2) = &team2 {
                    if user_info.positions.contains(t2) {
                        Some(t2.clone())
                    } else {
                        user_info.first_position.clone()
                    }
                } else {
                    user_info.first_position.clone()
                };

                let tm = pos.clone().or(team2.clone());
                (pos, tm)
            } else {
                (None, team2.clone())
            };

            if exclude_branches.contains(&branch_val) {
                total_filtered_rows += 1;
                continue;
            }

            let cat_val = cat_idx
                .and_then(|idx| record.get(idx))
                .unwrap_or("")
                .trim()
                .to_lowercase();

            if exclude_categories.contains(&cat_val) {
                let mut matches_exception = false;
                if let Some(exceptions) = params.category_exceptions {
                    for exc in exceptions {
                        if exc.category.trim().to_lowercase() == cat_val {
                            let branch_matches = exc.branch.as_ref().is_none_or(|b| {
                                let b_trim = b.trim().to_lowercase();
                                b_trim.is_empty()
                                    || b_trim == branch_val
                                    || (!branch_val.is_empty()
                                        && (b_trim.contains(&branch_val)
                                            || branch_val.contains(&b_trim)))
                            });

                            if branch_matches {
                                matches_exception = true;
                                if let Some(t) = exc.team.as_ref() {
                                    if !t.trim().is_empty() {
                                        team = Some(t.trim().to_string());
                                    }
                                }
                                break;
                            }
                        }
                    }
                }

                if !matches_exception {
                    total_filtered_rows += 1;
                    continue;
                }

                is_exception_val = "Yes";
            }

            if !gui_team_is_set {
                if let Some(start_dt) = filter_start_date_dt {
                    if let Some(created_dt) = created_at_idx
                        .and_then(|idx| record.get(idx))
                        .and_then(parse_created_at)
                    {
                        if created_dt < start_dt {
                            total_filtered_rows += 1;
                            continue;
                        }
                    }
                }
            }

            // Apply exclusions before deduplication so an excluded copy cannot
            // suppress a later, valid record with the same ticket ID.
            if !ticket_id_val_owned.trim().is_empty()
                && !seen_tickets.insert(ticket_id_val_owned.clone())
            {
                total_deduped_rows += 1;
                continue;
            }

            let mut aligned_record = StringRecord::new();
            for header_index in 0..source_column_count {
                let header = source_headers.get(header_index).unwrap_or("");
                let source_index = normalized
                    .iter()
                    .position(|source| source.trim().eq_ignore_ascii_case(header.trim()));
                let mut value = source_index
                    .and_then(|index| record.get(index))
                    .unwrap_or("");
                if is_gui_export && header.trim().eq_ignore_ascii_case("Team") {
                    value = team.as_deref().unwrap_or(value);
                }
                aligned_record.push_field(value);
            }

            aligned_record.push_field(position.as_deref().unwrap_or(""));
            if !has_gui_export {
                aligned_record.push_field(team.as_deref().unwrap_or(""));
            }
            aligned_record.push_field(is_exception_val);
            aligned_record.push_field(&month_val);

            all_records.push((ticket_id_val_owned, aligned_record));
        }
    }

    all_records.sort_by(|a, b| {
        let a_num = a.0.parse::<u64>().unwrap_or(0);
        let b_num = b.0.parse::<u64>().unwrap_or(0);
        if a_num > 0 && b_num > 0 {
            a_num.cmp(&b_num)
        } else {
            a.0.cmp(&b.0)
        }
    });

    Ok(ProcessResult {
        records: all_records,
        headers: out_headers,
        total_filtered_rows,
        total_deduped_rows,
        is_gui_export: has_gui_export,
    })
}

#[cfg(test)]
mod gui_team_tests {
    use super::{find_header_index, rename_header};
    use csv::StringRecord;
    #[test]
    fn raw_gui_api_headers_are_resolved_and_renamed_only_in_tasker_output() {
        let headers = StringRecord::from(vec![
            "id",
            "assigned_user.cognito_username",
            "type.name",
            "sub_type.name",
            "category.name",
            "branch.code",
            "created_at",
            "assigned_team.name",
            "updated_at",
        ]);
        assert_eq!(
            find_header_index(&headers, &["Display ID", "display_id", "Ticket Id", "id"]),
            Some(0)
        );
        assert_eq!(
            find_header_index(&headers, &["Assignee", "assigned_user.cognito_username"]),
            Some(1)
        );
        assert_eq!(
            find_header_index(&headers, &["Ticket Type", "type.name"]),
            Some(2)
        );
        assert_eq!(
            find_header_index(&headers, &["Team", "assigned_team.name"]),
            Some(7)
        );
        assert_eq!(
            find_header_index(&headers, &["Updated At", "updated_at"]),
            Some(8)
        );

        let mut output_headers = headers.clone();
        rename_header(&mut output_headers, "id", "Ticket Id");
        rename_header(
            &mut output_headers,
            "assigned_user.cognito_username",
            "Assignee",
        );
        rename_header(&mut output_headers, "type.name", "Ticket Type");
        assert_eq!(output_headers.get(0), Some("Ticket Id"));
        assert_eq!(output_headers.get(1), Some("Assignee"));
        assert_eq!(output_headers.get(2), Some("Ticket Type"));
        assert_eq!(
            headers.get(0),
            Some("id"),
            "source headers must remain unchanged"
        );
    }

    use super::process_files;
    use crate::tasker::csv_task::models::{CsvAnalysisParams, UserInfo};
    use std::collections::HashMap;
    use std::io::Write;

    #[test]
    fn gui_ticket_prefers_populated_assigned_team_when_team_column_is_blank() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("ticket_report_gui_team_fallback.csv");
        std::fs::write(&input, "Ticket Id,Assignee,Ticket Type,Ticket Sub-Type,Ticket Category,Branch,Created At,Team,assigned_team.name\nT1,alice,Inquiry,General,Other,Main,2026-12-01,,Actual GUI Team\n").unwrap();
        let params = CsvAnalysisParams {
            users_file: "",
            assignment_settings_file: "",
            download_path: "",
            output_file: "",
            minutes_ago: 0,
            start_date: None,
            exclude_branches: &[],
            exclude_categories: &[],
            category_exceptions: None,
        };
        let result = process_files(vec![input], &params, &HashMap::new(), &HashMap::new()).unwrap();
        let headers = result.headers.unwrap();
        let team_idx = headers.iter().position(|header| header == "Team").unwrap();
        let record = &result.records[0].1;
        assert_eq!(record.get(team_idx), Some("Actual GUI Team"));
        assert_eq!(headers.iter().filter(|header| *header == "Team").count(), 1);
    }
    #[test]
    fn gui_ticket_rows_use_team_column_and_fallback_for_blank_team_rows() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("ticket_report_gui_test.csv");
        let mut file = std::fs::File::create(&input).unwrap();
        writeln!(
            file,
            "Ticket Id,Assignee,Ticket Type,Ticket Sub-Type,Ticket Category,Branch,Created At,Team"
        )
        .unwrap();
        writeln!(
            file,
            "1,alice,GUI_Type,GUI_Subtype,GUI_Category,Main,2026-12-01,CRM Team"
        )
        .unwrap();
        writeln!(
            file,
            "2,bob,Legacy_Type,Legacy_Subtype,Legacy_Category,Main,2026-12-02,"
        )
        .unwrap();
        writeln!(
            file,
            "3,alice,GUI_Type,GUI_Subtype,Excluded_Category,ExcludedBranch,2026-11-01,Trusted Team"
        )
        .unwrap();
        writeln!(
            file,
            "4,alice,Legacy_Type,Legacy_Subtype,Legacy_Category,ExcludedBranch,2026-12-01,"
        )
        .unwrap();
        writeln!(
            file,
            "5,alice,GUI_Type,GUI_Subtype,Excluded_Category,Main,2026-12-03,Trusted Team"
        )
        .unwrap();
        writeln!(
            file,
            "6,alice,GUI_Type,GUI_Subtype,Allowed_Category,ExcludedBranch,2026-12-03,Trusted Team"
        )
        .unwrap();

        let users = HashMap::from([
            (
                "ALICE".to_string(),
                UserInfo {
                    positions: vec!["Legacy Alice Team".to_string()],
                    first_position: Some("Legacy Alice Team".to_string()),
                },
            ),
            (
                "BOB".to_string(),
                UserInfo {
                    positions: vec!["Legacy Bob Team".to_string()],
                    first_position: Some("Legacy Bob Team".to_string()),
                },
            ),
        ]);
        let exclude_branches = vec!["ExcludedBranch".to_string()];
        let exclude_categories = vec!["excluded_category".to_string()];
        let params = CsvAnalysisParams {
            users_file: "",
            assignment_settings_file: "",
            download_path: "",
            output_file: "",
            minutes_ago: 0,
            start_date: Some("2026-12-02"),
            exclude_branches: &exclude_branches,
            exclude_categories: &exclude_categories,
            category_exceptions: None,
        };

        let result = process_files(vec![input], &params, &users, &HashMap::new()).unwrap();
        let headers = result.headers.unwrap();
        let team_idx = headers
            .iter()
            .position(|header| header.eq_ignore_ascii_case("team"))
            .unwrap();
        assert_eq!(
            headers
                .iter()
                .filter(|header| header.eq_ignore_ascii_case("team"))
                .count(),
            1
        );
        let type_idx = headers
            .iter()
            .position(|header| header.eq_ignore_ascii_case("Ticket Type"))
            .unwrap();
        let rows = result
            .records
            .into_iter()
            .map(|(_, record)| {
                (
                    record.get(0).unwrap().to_string(),
                    (
                        record.get(team_idx).unwrap_or("").to_string(),
                        record.get(type_idx).unwrap_or("").to_string(),
                    ),
                )
            })
            .collect::<HashMap<_, _>>();

        assert_eq!(rows.get("1").map(|row| row.0.as_str()), Some("CRM Team"));
        assert_eq!(rows.get("1").map(|row| row.1.as_str()), Some("GUI_Type"));
        assert_eq!(
            rows.get("2").map(|row| row.0.as_str()),
            Some("Legacy Bob Team")
        );
        assert_eq!(rows.get("2").map(|row| row.1.as_str()), Some("Legacy Type"));
        assert!(
            !rows.contains_key("3"),
            "GUI rows with a populated Team must still honor excluded branches"
        );
        assert!(
            !rows.contains_key("4"),
            "Blank-Team GUI rows must retain branch exclusions"
        );
        assert!(
            !rows.contains_key("5"),
            "GUI rows with a populated Team must still honor excluded categories"
        );
        assert!(
            !rows.contains_key("6"),
            "GUI rows with a populated Team must still honor excluded branches"
        );
        assert_eq!(result.total_filtered_rows, 4);
    }
    #[test]
    fn gui_ticket_files_with_different_columns_and_orders_are_aligned() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("ticket_report_gui_first.csv");
        let second = dir.path().join("ticket_report_gui_second.csv");
        std::fs::write(
            &first,
            "Ticket Id,Ticket Type,Branch,Created At,Team,First Extra\nT1,Inquiry,Main,2026-12-01,CRM Team,first-value\n",
        )
        .unwrap();
        std::fs::write(
            &second,
            "Second Extra,Created At,Branch,Ticket Id,Ticket Type\nsecond-value,2026-12-02,Main,T2,Follow Up\n",
        )
        .unwrap();

        let params = CsvAnalysisParams {
            users_file: "",
            assignment_settings_file: "",
            download_path: "",
            output_file: "",
            minutes_ago: 0,
            start_date: None,
            exclude_branches: &[],
            exclude_categories: &[],
            category_exceptions: None,
        };
        let result = process_files(
            vec![first, second],
            &params,
            &HashMap::new(),
            &HashMap::new(),
        )
        .unwrap();

        let headers = result.headers.unwrap();
        let first_extra = headers
            .iter()
            .position(|header| header == "First Extra")
            .unwrap();
        let second_extra = headers
            .iter()
            .position(|header| header == "Second Extra")
            .unwrap();
        let team = headers.iter().position(|header| header == "Team").unwrap();
        assert_eq!(result.records.len(), 2);
        for (_, row) in &result.records {
            assert_eq!(
                row.len(),
                headers.len(),
                "every row must match the union header"
            );
        }

        let rows = result
            .records
            .iter()
            .map(|(_, row)| row)
            .collect::<Vec<_>>();
        assert_eq!(rows[0].get(0), Some("T1"));
        assert_eq!(rows[0].get(first_extra), Some("first-value"));
        assert_eq!(rows[0].get(second_extra), Some(""));
        assert_eq!(rows[0].get(team), Some("CRM Team"));
        assert_eq!(rows[1].get(0), Some("T2"));
        assert_eq!(rows[1].get(first_extra), Some(""));
        assert_eq!(rows[1].get(second_extra), Some("second-value"));
        assert_eq!(rows[1].get(team), Some(""));
    }
    #[test]
    fn gui_created_at_and_created_on_generate_month_and_apply_category_exclusions() {
        let dir = tempfile::tempdir().unwrap();
        let created_at = dir.path().join("ticket_report_gui_created_at.csv");
        let created_on = dir.path().join("ticket_report_gui_created_on.csv");
        std::fs::write(
            &created_at,
            "Ticket Id,Created At,Ticket Category,Status,Team\nT-1,2026-12-03T10:00:00Z,General,Open,Team A\nT-2,2026-12-04T10:00:00Z,Incomplete Reservation,Open,Team A\n",
        ).unwrap();
        std::fs::write(
            &created_on,
            "Team,Status,Ticket Category,Created On,Ticket Id\nTeam B,Open,General,2026-11-21T09:30:00Z,T-3\n",
        ).unwrap();

        let params = CsvAnalysisParams {
            users_file: "",
            assignment_settings_file: "",
            download_path: "",
            output_file: "",
            minutes_ago: 0,
            start_date: None,
            exclude_branches: &[],
            exclude_categories: &["Incomplete Reservation".to_string()],
            category_exceptions: None,
        };
        let result = process_files(
            vec![created_at, created_on],
            &params,
            &HashMap::new(),
            &HashMap::new(),
        )
        .unwrap();
        let headers = result.headers.unwrap();
        let id_idx = headers.iter().position(|h| h == "Ticket Id").unwrap();
        let month_idx = headers.iter().position(|h| h == "Month").unwrap();
        let created_idx = headers.iter().position(|h| h == "Created At").unwrap();
        assert_eq!(
            result.records.len(),
            2,
            "excluded categories must not enter results"
        );
        let by_id = result
            .records
            .iter()
            .map(|(_, row)| (row.get(id_idx).unwrap().to_string(), row.clone()))
            .collect::<HashMap<_, _>>();
        assert_eq!(by_id["T-1"].get(month_idx), Some("Dec-2026"));
        assert_eq!(by_id["T-3"].get(month_idx), Some("Nov-2026"));
        assert_eq!(by_id["T-3"].get(created_idx), Some("2026-11-21T09:30:00Z"));
        assert!(!by_id.contains_key("T-2"));
    }
}
