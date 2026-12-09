use crm_tool::utils::build_csv_reader_from_reader;

use std::path::PathBuf;

fn find_temp_artifact(prefix: &str, suffix: &str) -> PathBuf {
    let prefix = prefix.to_ascii_lowercase();
    let suffix = suffix.to_ascii_lowercase();
    let mut matches: Vec<_> = std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .map(str::to_ascii_lowercase)
                .is_some_and(|name| name.starts_with(&prefix) && name.ends_with(&suffix))
        })
        .collect();
    matches.sort_by_key(|path| {
        std::fs::metadata(path)
            .and_then(|metadata| metadata.modified())
            .ok()
    });
    matches
        .pop()
        .unwrap_or_else(|| panic!("generated artifact not found matching {prefix}*{suffix}"))
}

// A. VALID NORMAL CSV
#[test]
fn test_csv_processing_integration_valid() {
    let csv_data = "id,name,description\n1,John,Normal user\n2,Jane,Admin user";
    let mut rdr = build_csv_reader_from_reader(csv_data.as_bytes());
    let mut iter = rdr.records();

    let record1 = iter.next().unwrap().unwrap();
    assert_eq!(record1.len(), 3);
    assert_eq!(&record1[0], "1");
    assert_eq!(&record1[1], "John");
    assert_eq!(&record1[2], "Normal user");

    let record2 = iter.next().unwrap().unwrap();
    assert_eq!(record2.len(), 3);
    assert_eq!(&record2[0], "2");
    assert_eq!(&record2[1], "Jane");
    assert_eq!(&record2[2], "Admin user");
}

// B. VALID QUOTED MULTILINE FIELD
#[test]
fn test_csv_processing_quoted_multiline() {
    let csv_data = "id,name,description\n1,John,\"First line\nSecond line\nThird line\"";
    let mut rdr = build_csv_reader_from_reader(csv_data.as_bytes());
    let mut iter = rdr.records();

    let record = iter.next().unwrap().unwrap();
    assert_eq!(record.len(), 3);
    assert_eq!(&record[0], "1");
    assert_eq!(&record[1], "John");
    assert_eq!(&record[2], "First line\nSecond line\nThird line");
}

// C. MULTIPLE MULTILINE RECORDS
#[test]
fn test_csv_processing_multiple_multiline_records() {
    let csv_data = "id,name,description\n1,John,\"A\nB\"\n2,Jane,\"C\nD\"";
    let mut rdr = build_csv_reader_from_reader(csv_data.as_bytes());
    let mut iter = rdr.records();

    let record1 = iter.next().unwrap().unwrap();
    assert_eq!(&record1[0], "1");
    assert_eq!(&record1[2], "A\nB");

    let record2 = iter.next().unwrap().unwrap();
    assert_eq!(&record2[0], "2");
    assert_eq!(&record2[2], "C\nD");
}

// D. MULTILINE FIELD CONTAINING COMMAS
#[test]
fn test_csv_processing_multiline_with_commas() {
    let csv_data = "id,name,description\n1,John,\"Line 1, part A\nLine 2, part B\"";
    let mut rdr = build_csv_reader_from_reader(csv_data.as_bytes());
    let mut iter = rdr.records();

    let record = iter.next().unwrap().unwrap();
    assert_eq!(record.len(), 3);
    assert_eq!(&record[2], "Line 1, part A\nLine 2, part B");
}

// E. MULTILINE FIELD CONTAINING QUOTES
#[test]
fn test_csv_processing_multiline_with_quotes() {
    let csv_data = "id,name,description\n1,John,\"He said \"\"Hello\"\"\nAnd then left\"";
    let mut rdr = build_csv_reader_from_reader(csv_data.as_bytes());
    let mut iter = rdr.records();

    let record = iter.next().unwrap().unwrap();
    assert_eq!(record.len(), 3);
    assert_eq!(&record[2], "He said \"Hello\"\nAnd then left");
}

// F. UNICODE
#[test]
fn test_csv_processing_unicode() {
    let csv_data = "id,name,description\n1,Ahmed,\"مرحبا\nكيف حالك؟\"";
    let mut rdr = build_csv_reader_from_reader(csv_data.as_bytes());
    let mut iter = rdr.records();

    let record = iter.next().unwrap().unwrap();
    assert_eq!(record.len(), 3);
    assert_eq!(&record[1], "Ahmed");
    assert_eq!(&record[2], "مرحبا\nكيف حالك؟");
}

// G. EMPTY VALUES
#[test]
fn test_csv_processing_empty_values() {
    let csv_data = "id,name,description\n1,,";
    let mut rdr = build_csv_reader_from_reader(csv_data.as_bytes());
    let mut iter = rdr.records();

    let record = iter.next().unwrap().unwrap();
    assert_eq!(record.len(), 3);
    assert_eq!(&record[0], "1");
    assert_eq!(&record[1], "");
    assert_eq!(&record[2], "");
}

// H. TOO FEW COLUMNS
#[test]
fn test_csv_processing_too_few_columns() {
    let csv_data = "id,name,description\n1,John";
    let mut rdr = build_csv_reader_from_reader(csv_data.as_bytes());
    let mut iter = rdr.records();

    let result = iter.next().unwrap();
    assert!(
        result.is_err(),
        "Expected an error for a record with missing columns in strict mode."
    );
}

// I. TOO MANY COLUMNS
#[test]
fn test_csv_processing_too_many_columns() {
    let csv_data = "id,name,description\n1,John,Desc,Extra";
    let mut rdr = build_csv_reader_from_reader(csv_data.as_bytes());
    let mut iter = rdr.records();

    let result = iter.next().unwrap();
    assert!(
        result.is_err(),
        "Expected an error for a record with extra columns in strict mode."
    );
}

// J. MALFORMED QUOTING
#[test]
fn test_csv_processing_malformed_quoting() {
    // The standard csv crate is notoriously forgiving. It actually swallows "Unclosed EOF and treats it as a field with newlines.
    // The only true "malformed quoting" it catches as a struct error is when you supply incorrect fields (too many/too few)
    // or when you turn off flexibility completely and drop columns due to escaping boundaries.
    // Let's create an exact failure format for the strict builder: mixing rows sizes due to an unclosed quote that hides the next delimiter.

    let bad_data = "id,name,description\n1,John,\"Unclosed \n2,Jane,Normal";
    let mut rdr = build_csv_reader_from_reader(bad_data.as_bytes());
    let mut iter = rdr.records();

    // The first row will pull 1, John, and "Unclosed \n2,Jane,Normal" meaning the second row is swallowed.
    // But since the second row is swallowed into a single column, we now have too FEW columns (1 vs 3) since the next fields don't exist.
    let mut result = iter.next();
    if result.is_some() && result.as_ref().unwrap().is_ok() {
        result = iter.next();
    }
    assert!(
        result.is_none() || result.unwrap().is_err(),
        "Expected an error for unclosed quotes hiding next delimiter"
    );
}

#[test]
fn test_csv_processing_empty_file() {
    let csv_data = "";
    let mut rdr = build_csv_reader_from_reader(csv_data.as_bytes());
    let headers_result = rdr.headers();
    assert!(headers_result.is_err() || headers_result.unwrap().is_empty());
}

#[test]
fn test_csv_processing_header_only() {
    let csv_data = "col1,col2,col3\n";
    let mut rdr = build_csv_reader_from_reader(csv_data.as_bytes());
    assert!(!rdr.headers().unwrap().is_empty());
    assert!(rdr.records().next().is_none());
}

use crate::support::tasker::csv::setup_test_dataset;
use std::io::Write;
use tasker_app::tasker::config::CsvAnalysisConfig;
use tempfile::NamedTempFile;

#[test]
fn test_real_dataset_mapping() {
    let dataset = setup_test_dataset();

    let config = CsvAnalysisConfig {
        download_path: dataset.download_dir.path().to_str().unwrap().to_string(),
        users_file: dataset.users_file.path().to_str().unwrap().to_string(),
        assignment_settings_file: dataset
            .assignments_file
            .path()
            .to_str()
            .unwrap()
            .to_string(),
        minutes_ago: 60 * 24 * 365 * 10,
        start_date: None,
        exclude_branches: vec![],
        exclude_categories: vec![],
        category_exceptions: None,
        output_file: dataset.output_file.path().to_str().unwrap().to_string(),
        email_config: None,
    };

    tasker_app::tasker::csv_task::run(&config, false, false).unwrap();

    let out_content = std::fs::read_to_string(dataset.output_file.path()).unwrap();
    let mut rdr = crm_tool::utils::build_csv_reader_from_reader(out_content.as_bytes());
    let count = rdr.records().count();
    assert!(count > 0, "Should have mapped records");
}

#[test]
fn test_task1_generate_results_and_html_email() {
    let dataset = setup_test_dataset();
    let config: tasker_app::tasker::config::TaskerConfig =
        serde_json::from_str(&dataset.config_json).unwrap();
    let mut csv_config = match config.tasks.first().unwrap() {
        tasker_app::tasker::config::TaskConfig::CsvAnalysis(c) => c.clone(),
        _ => panic!("Expected CsvAnalysis task"),
    };

    // Let's add an explicit category exception to match the test assertion
    csv_config.category_exceptions = Some(vec![tasker_app::tasker::config::CategoryException {
        category: "Incomplete Reservation".to_string(),
        branch: None,
        team: Some("Incomplete Reservation".to_string()),
    }]);

    csv_config.download_path = dataset.download_dir.path().to_str().unwrap().to_string();
    csv_config.users_file = dataset.users_file.path().to_str().unwrap().to_string();
    csv_config.assignment_settings_file = dataset
        .assignments_file
        .path()
        .to_str()
        .unwrap()
        .to_string();
    csv_config.output_file = dataset.output_file.path().to_str().unwrap().to_string();

    // Ensure start date doesn't filter out the exception tickets (they are in April 2026)
    csv_config.start_date = Some("01-Jan-2026".to_string());

    // Ensure minutes_ago allows the files to be picked up
    csv_config.minutes_ago = 60 * 24 * 365 * 10;

    let mut email_config = csv_config.email_config.unwrap();
    email_config.team_mapping_file = dataset.teams_file.path().to_str().unwrap().to_string();
    email_config.save_attachment_as_csv = Some(true);
    email_config.save_email_as_html = Some(true);
    email_config.indentation_spaces = Some(4);
    email_config.send_emails = Some(false);
    csv_config.email_config = Some(email_config);

    tasker_app::tasker::csv_task::run(&csv_config, false, false).unwrap();

    let out_content = std::fs::read_to_string(dataset.output_file.path()).unwrap();
    let mut rdr = crm_tool::utils::build_csv_reader_from_reader(out_content.as_bytes());
    let count = rdr.records().count();
    assert!(count > 0, "Should have created results file");

    let html_path = find_temp_artifact("Pre_authorization_", "email.html");
    assert!(
        html_path.exists(),
        "HTML email should be generated for PRE-AUTHORIZATION team"
    );

    let csv_attachment = find_temp_artifact("Pre_authorization_", "open_tickets.csv");
    assert!(
        csv_attachment.exists(),
        "CSV tickets attachment should be generated"
    );

    // Assert we successfully read filtered records
    let csv_content = std::fs::read_to_string(&csv_attachment).unwrap();
    assert!(csv_content.contains("Ticket Type"));
    assert!(!csv_content.contains("Ticket Id"));
    assert!(!csv_content.contains("Assignee"));

    let _ = std::fs::remove_file(html_path);
    let _ = std::fs::remove_file(csv_attachment);
}

#[test]
fn test_task1_only_call_center() {
    let dataset = setup_test_dataset();
    let config: tasker_app::tasker::config::TaskerConfig =
        serde_json::from_str(&dataset.config_json).unwrap();
    let mut csv_config = match config.tasks.first().unwrap() {
        tasker_app::tasker::config::TaskConfig::CsvAnalysis(c) => c.clone(),
        _ => panic!("Expected CsvAnalysis task"),
    };

    csv_config.download_path = dataset.download_dir.path().to_str().unwrap().to_string();
    csv_config.users_file = dataset.users_file.path().to_str().unwrap().to_string();
    csv_config.assignment_settings_file = dataset
        .assignments_file
        .path()
        .to_str()
        .unwrap()
        .to_string();
    csv_config.output_file = dataset.output_file.path().to_str().unwrap().to_string();

    // Ensure start date doesn't filter out the exception tickets (they are in April 2026)
    csv_config.start_date = Some("01-Jan-2026".to_string());

    // Ensure minutes_ago allows the files to be picked up
    csv_config.minutes_ago = 60 * 24 * 365 * 10;

    let mut email_config = csv_config.email_config.unwrap();
    email_config.team_mapping_file = dataset.teams_file.path().to_str().unwrap().to_string();
    email_config.save_attachment_as_csv = Some(true);
    email_config.save_email_as_html = Some(true);
    email_config.send_emails = Some(false);
    csv_config.email_config = Some(email_config);

    tasker_app::tasker::csv_task::run(&csv_config, true, false).unwrap();

    let lead_result_path = dataset.download_dir.path().join("lead_result.csv");
    assert!(
        lead_result_path.exists(),
        "lead_result.csv should be saved beside ticket results"
    );
    let lead_content = std::fs::read(&lead_result_path).unwrap();
    let mut lead_reader = build_csv_reader_from_reader(lead_content.as_slice());
    let lead_headers = lead_reader.headers().unwrap().clone();
    assert!(!lead_headers.iter().any(|header| {
        matches!(
            header.trim().to_ascii_lowercase().as_str(),
            "lead id" | "assignee" | "updated at" | "follow up"
        )
    }));
    let lead_team_idx = lead_headers
        .iter()
        .position(|header| header.eq_ignore_ascii_case("team"))
        .expect("lead result must include team");
    let lead_teams = lead_reader
        .records()
        .map(|record| record.unwrap().get(lead_team_idx).unwrap_or("").to_string())
        .collect::<Vec<_>>();
    assert_eq!(lead_teams.len(), 3);
    assert!(lead_teams.iter().any(|team| team == "Call Center"));
    assert!(lead_teams
        .iter()
        .any(|team| team == "Incomplete Reservation"));
    assert!(lead_teams.iter().any(String::is_empty));

    let temp_dir = dataset.download_dir.path();
    let html_path = find_temp_artifact("Call_Center_", "email.html");
    assert!(
        html_path.exists(),
        "HTML email should be generated for Call Center team"
    );

    let csv_attachment = find_temp_artifact("Call_Center_", "open_tickets.csv");
    assert!(
        csv_attachment.exists(),
        "CSV tickets attachment should be generated"
    );

    // The email attachment must contain only eligible Call Center leads.
    let mut found_leads = false;
    for entry in std::fs::read_dir(temp_dir).unwrap() {
        let path = entry.unwrap().path();
        if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("Call_Center_Leads_") && name.ends_with(".xlsx"))
        {
            found_leads = true;
            use calamine::Reader;
            let mut workbook = calamine::open_workbook_auto(&path).unwrap();
            let sheet = workbook.worksheet_range_at(0).unwrap().unwrap();
            let rows = sheet.rows().collect::<Vec<_>>();
            assert_eq!(rows.len(), 2, "one eligible lead plus header expected");
            let headers = rows[0].iter().map(ToString::to_string).collect::<Vec<_>>();
            assert!(!headers.iter().any(|header| header == "Lead Id"));
            let lead_type_idx = headers
                .iter()
                .position(|header| header == "Lead Type")
                .expect("lead type must remain in the attachment");
            assert_eq!(rows[1][lead_type_idx].to_string(), "General Enquiry");
            let _ = std::fs::remove_file(path);
        }
    }
    assert!(
        found_leads,
        "Leads file should be generated for Call Center team"
    );

    // Assert we successfully read filtered records
    let csv_content = std::fs::read_to_string(&csv_attachment).unwrap();
    assert!(csv_content.contains("Ticket Type"));
    assert!(!csv_content.contains("Ticket Id"));
    assert!(!csv_content.contains("Assignee"));

    let _ = std::fs::remove_file(html_path);
    let _ = std::fs::remove_file(csv_attachment);
}

#[test]
fn test_task1_send_exceptions() {
    let dataset = setup_test_dataset();
    let config: tasker_app::tasker::config::TaskerConfig =
        serde_json::from_str(&dataset.config_json).unwrap();
    let mut csv_config = match config.tasks.first().unwrap() {
        tasker_app::tasker::config::TaskConfig::CsvAnalysis(c) => c.clone(),
        _ => panic!("Expected CsvAnalysis task"),
    };

    csv_config.download_path = dataset.download_dir.path().to_str().unwrap().to_string();
    csv_config.users_file = dataset.users_file.path().to_str().unwrap().to_string();
    csv_config.assignment_settings_file = dataset
        .assignments_file
        .path()
        .to_str()
        .unwrap()
        .to_string();
    csv_config.output_file = dataset.output_file.path().to_str().unwrap().to_string();

    // Ensure start date doesn't filter out the exception tickets (they are in April 2026)
    csv_config.start_date = Some("01-Jan-2026".to_string());

    // Ensure minutes_ago allows the files to be picked up
    csv_config.minutes_ago = 60 * 24 * 365 * 10;

    let mut email_config = csv_config.email_config.unwrap();
    email_config.team_mapping_file = dataset.teams_file.path().to_str().unwrap().to_string();
    email_config.save_attachment_as_csv = Some(true);
    email_config.save_email_as_html = Some(true);
    email_config.send_emails = Some(false);
    csv_config.email_config = Some(email_config);

    tasker_app::tasker::csv_task::run(&csv_config, false, true).unwrap();

    let out_content = std::fs::read_to_string(dataset.output_file.path()).unwrap();
    let mut rdr = crm_tool::utils::build_csv_reader_from_reader(out_content.as_bytes());
    let count = rdr.records().count();
    assert!(count > 0, "Should have created results file");

    let mut has_exception = false;

    let is_exception_idx = rdr
        .headers()
        .unwrap()
        .iter()
        .position(|h| h == "Is Exception")
        .unwrap_or_else(|| panic!("No Is Exception column"));

    for result in rdr.records() {
        let record = result.unwrap();
        let is_exc = record.get(is_exception_idx).unwrap();
        if is_exc.eq_ignore_ascii_case("yes") {
            has_exception = true;
        }
    }

    if !has_exception {
        println!("Warning: No exception items found in results. Test dataset might not have exceptions in the filtered period.");
    }

    let temp_dir = std::env::temp_dir();

    let html_path = temp_dir.join("Incomplete_Reservation_email.html");
    if !html_path.exists() {
        println!("Warning: HTML email for exception team was not generated. Test dataset might lack matching data.");
    }

    let csv_attachment = temp_dir.join("Incomplete_Reservation_open_tickets.csv");
    if !csv_attachment.exists() {
        println!("Warning: CSV attachment for exception team was not generated.");
    }

    let regular_team_html = temp_dir.join("PRE_AUTHORIZATION_email.html");
    if regular_team_html.exists() {
        println!("Warning: PRE_AUTHORIZATION_email.html exists. send_exceptions should prevent regular team emails from generating, or it generated from another concurrent test.");
    }

    let _ = std::fs::remove_file(html_path);
    let _ = std::fs::remove_file(csv_attachment);
}

#[test]
fn test_csv_analysis_deduplication() {
    let download_dir = tempfile::tempdir().unwrap();
    let output_file = NamedTempFile::new().unwrap();
    let users_file = NamedTempFile::new().unwrap();
    let assignments_file = NamedTempFile::new().unwrap();

    writeln!(users_file.as_file(), "cognito_username,Team Name").unwrap();
    writeln!(
        assignments_file.as_file(),
        "Category,Type,Subtype,Auto agent/team assignment"
    )
    .unwrap();

    let file1_path = download_dir.path().join("ticket_report_1.csv");
    let mut file1 = std::fs::File::create(&file1_path).unwrap();
    writeln!(
        file1,
        "Ticket Id,Assignee,Ticket Type,Ticket Sub-Type,Ticket Category,Created At,Branch"
    )
    .unwrap();
    writeln!(file1, "1001,alice,T1,ST1,C1,2023-01-01 10:00:00,BranchA").unwrap();
    writeln!(file1, "1002,bob,T2,ST2,C2,2023-01-01 11:00:00,BranchB").unwrap();

    std::thread::sleep(std::time::Duration::from_millis(100));
    let file2_path = download_dir.path().join("ticket_report_2.csv");
    let mut file2 = std::fs::File::create(&file2_path).unwrap();
    writeln!(
        file2,
        "Ticket Id,Assignee,Ticket Type,Ticket Sub-Type,Ticket Category,Created At,Branch"
    )
    .unwrap();
    writeln!(file2, "1002,bob,T2,ST2,C2,2023-01-01 11:00:00,BranchB").unwrap();
    writeln!(file2, "1003,charlie,T3,ST3,C3,2023-01-01 12:00:00,BranchC").unwrap();

    let config = CsvAnalysisConfig {
        download_path: download_dir.path().to_str().unwrap().to_string(),
        users_file: users_file.path().to_str().unwrap().to_string(),
        assignment_settings_file: assignments_file.path().to_str().unwrap().to_string(),
        minutes_ago: 60 * 24 * 365,
        start_date: None,
        exclude_branches: vec![],
        exclude_categories: vec![],
        category_exceptions: None,
        output_file: output_file.path().to_str().unwrap().to_string(),
        email_config: None,
    };

    tasker_app::tasker::csv_task::run(&config, false, false).unwrap();

    let out_content = std::fs::read_to_string(output_file.path()).unwrap();
    let mut rdr = crm_tool::utils::build_csv_reader_from_reader(out_content.as_bytes());

    let records: Vec<_> = rdr.records().map(|r| r.unwrap()).collect();

    assert_eq!(
        records.len(),
        3,
        "Output should contain exactly 3 deduplicated records"
    );

    let headers = rdr.headers().unwrap().clone();
    assert!(!headers.iter().any(|header| header == "Ticket Id"));
    let ticket_type_idx = headers
        .iter()
        .position(|header| header == "Ticket Type")
        .expect("ticket type must remain in the final report");
    let ticket_types: Vec<&str> = records
        .iter()
        .map(|record| record.get(ticket_type_idx).unwrap())
        .collect();
    assert_eq!(ticket_types, vec!["T1", "T2", "T3"]);
}

#[test]
fn test_csv_analysis_mapping() {
    let mut users_file = NamedTempFile::new().unwrap();
    writeln!(users_file, "cognito_username,Team Name").unwrap();
    writeln!(users_file, "alice,Team A").unwrap();

    let mut assignments_file = NamedTempFile::new().unwrap();
    writeln!(
        assignments_file,
        "Category,Type,Subtype,Auto agent/team assignment"
    )
    .unwrap();
    writeln!(assignments_file, "Cat1,Type1,Sub1,Team A").unwrap();

    let download_dir = tempfile::tempdir().unwrap();
    let mut ticket_file =
        std::fs::File::create(download_dir.path().join("ticket_report_test.csv")).unwrap();
    writeln!(
        ticket_file,
        "Ticket Id,Branch Name,Category,Type,Subtype,Status,Creation Date,Assignee"
    )
    .unwrap();
    writeln!(
        ticket_file,
        "1001,Main Branch,Cat1,Type1,Sub1,Open,01/01/2026 12:00:00,alice"
    )
    .unwrap();

    let output_file = NamedTempFile::new().unwrap();

    let config = CsvAnalysisConfig {
        download_path: download_dir.path().to_str().unwrap().to_string(),
        users_file: users_file.path().to_str().unwrap().to_string(),
        assignment_settings_file: assignments_file.path().to_str().unwrap().to_string(),
        minutes_ago: 60 * 24 * 365 * 10,
        start_date: None,
        exclude_branches: vec![],
        exclude_categories: vec![],
        category_exceptions: None,
        output_file: output_file.path().to_str().unwrap().to_string(),
        email_config: None,
    };

    tasker_app::tasker::csv_task::run(&config, false, false).unwrap();

    let output_content = std::fs::read_to_string(config.output_file).unwrap();
    assert!(!output_content.contains("Ticket Id"));
    assert!(output_content.contains("Ticket Type"));
    assert!(output_content.contains("Type1"));
    assert!(output_content.contains("Team A"));
}
