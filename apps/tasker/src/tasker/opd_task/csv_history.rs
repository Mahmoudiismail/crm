use anyhow::Result;
use csv::{ReaderBuilder, StringRecord};
use jiff::civil::{Date, DateTime, Time};
use std::path::Path;

#[derive(Debug)]
pub struct CusHistory {
    pub records: Vec<StringRecord>,
    pub headers: StringRecord,
    pub latest_archived_dt: Option<DateTime>,
    pub hour_columns: Vec<String>,
}

pub fn parse_ksa_date(date_str: &str) -> Option<Date> {
    for format in ["%Y-%m-%d", "%m/%d/%Y", "%d/%m/%Y"] {
        if let Ok(date) = Date::strptime(format, date_str) {
            return Some(date);
        }
    }
    None
}

fn parse_hour(value: &str) -> Option<Time> {
    Time::strptime("%H:%M", value)
        .or_else(|_| Time::strptime("%-H:%M", value))
        .ok()
}

pub fn read_history(cus_input_path: &Path) -> Result<CusHistory> {
    let mut cus_records = Vec::new();
    let mut latest_archived_dt: Option<DateTime> = None;
    let mut hour_columns: Vec<String> = Vec::new();
    let cus_headers;

    if cus_input_path.exists() {
        let mut rdr = ReaderBuilder::new()
            .has_headers(true)
            .from_path(cus_input_path)?;

        cus_headers = rdr.headers()?.clone();
        for header in cus_headers.iter() {
            if header != "KSA Time" && header != "D" {
                if let Some(time) = parse_hour(header) {
                    hour_columns.push(time.strftime("%H:00").to_string());
                }
            }
        }

        for result in rdr.records() {
            let rec = result?;
            cus_records.push(rec.clone());

            if let Some(ksa_idx) = cus_headers.iter().position(|h| h == "KSA Time") {
                if let Some(ksa_str) = rec.get(ksa_idx) {
                    if let Some(ksa_date) = parse_ksa_date(ksa_str) {
                        for (i, header) in cus_headers.iter().enumerate() {
                            if header == "KSA Time" || header == "D" {
                                continue;
                            }
                            if let Some(time) = parse_hour(header) {
                                if rec.get(i).is_some_and(|value| !value.is_empty()) {
                                    let dt = time.to_datetime(ksa_date);
                                    if latest_archived_dt.is_none_or(|latest| dt > latest) {
                                        latest_archived_dt = Some(dt);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    } else {
        cus_headers = StringRecord::from(vec!["KSA Time", "D"]);
    }

    Ok(CusHistory {
        records: cus_records,
        headers: cus_headers,
        latest_archived_dt,
        hour_columns,
    })
}
