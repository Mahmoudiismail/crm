use super::models::CusRow;
use crate::tasker::opd_task::csv_history::parse_ksa_date;
use csv::StringRecord;
use jiff::civil::{Date, Time};
use std::collections::{HashMap, HashSet};

#[derive(Debug)]
pub struct MergeContext {
    pub all_hours: Vec<String>,
    pub other_cols: Vec<String>,
    pub final_rows: Vec<CusRow>,
}

fn parse_hour(value: &str) -> Option<Time> {
    Time::strptime("%H:%M", value)
        .or_else(|_| Time::strptime("%-H:%M", value))
        .ok()
}

pub fn merge_data(
    cus_records: Vec<StringRecord>,
    cus_headers: &StringRecord,
    hour_columns: Vec<String>,
    new_data: HashMap<(Date, String), i64>,
) -> MergeContext {
    let mut all_hours_set: HashSet<String> = hour_columns.into_iter().collect();
    for (_date, hour) in new_data.keys() {
        all_hours_set.insert(hour.clone());
    }
    let mut all_hours: Vec<String> = all_hours_set.into_iter().collect();
    all_hours.sort();

    let mut other_cols = Vec::new();
    for header in cus_headers.iter() {
        if header != "KSA Time" && header != "D" && !all_hours.contains(&header.to_string()) {
            other_cols.push(header.to_string());
        }
    }

    let ksa_idx = cus_headers
        .iter()
        .position(|header| header == "KSA Time")
        .unwrap_or(0);
    let mut current_rows = Vec::new();
    for rec in cus_records {
        if let Some(ksa_str) = rec.get(ksa_idx) {
            if let Some(ksa_date) = parse_ksa_date(ksa_str) {
                let mut row = CusRow {
                    ksa_time: ksa_date,
                    day: String::new(),
                    times: HashMap::new(),
                    others: HashMap::new(),
                };
                for (i, header) in cus_headers.iter().enumerate() {
                    let value = rec.get(i).unwrap_or("").to_string();
                    if header == "D" {
                        row.day = value;
                    } else if header == "KSA Time" {
                        // Date is already parsed.
                    } else if let Some(time) = parse_hour(header) {
                        let normalized_hour = time.strftime("%H:00").to_string();
                        if all_hours.contains(&normalized_hour) && !value.is_empty() {
                            row.times.insert(normalized_hour, value);
                        }
                    } else {
                        row.others.insert(header.to_string(), value);
                    }
                }
                current_rows.push(row);
            }
        }
    }

    for ((date, hour), value) in new_data {
        let mut row = CusRow {
            ksa_time: date,
            day: String::new(),
            times: HashMap::new(),
            others: HashMap::new(),
        };
        row.times.insert(hour, value.to_string());
        current_rows.push(row);
    }

    let mut grouped: HashMap<Date, Vec<CusRow>> = HashMap::new();
    for row in current_rows {
        grouped.entry(row.ksa_time).or_default().push(row);
    }

    let mut final_rows = Vec::new();
    for (date, date_rows) in grouped {
        let day_str = date.strftime("%a").to_string();
        let overlap = all_hours.iter().any(|hour| {
            date_rows
                .iter()
                .filter(|row| row.times.contains_key(hour))
                .count()
                > 1
        });

        if overlap {
            for mut row in date_rows {
                row.day = day_str.clone();
                final_rows.push(row);
            }
        } else {
            let mut merged_times = HashMap::new();
            let mut merged_others = HashMap::new();
            for row in date_rows {
                for (key, value) in row.times {
                    merged_times.insert(key, value);
                }
                for (key, value) in row.others {
                    if !value.is_empty() {
                        merged_others.insert(key, value);
                    }
                }
            }
            final_rows.push(CusRow {
                ksa_time: date,
                day: day_str,
                times: merged_times,
                others: merged_others,
            });
        }
    }

    final_rows.sort_by_key(|row| row.ksa_time);
    MergeContext {
        all_hours,
        other_cols,
        final_rows,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_merge_no_overlap() {
        let mut new_data = HashMap::new();
        let date = Date::new(2024, 1, 1).unwrap();
        new_data.insert((date, "08:00".to_string()), 10);
        new_data.insert((date, "09:00".to_string()), 15);

        let headers = StringRecord::from(vec!["KSA Time", "D"]);
        let context = merge_data(vec![], &headers, vec![], new_data);

        assert_eq!(context.final_rows.len(), 1);
        assert_eq!(context.final_rows[0].times.get("08:00").unwrap(), "10");
        assert_eq!(context.final_rows[0].times.get("09:00").unwrap(), "15");
        assert_eq!(context.final_rows[0].day, "Mon");
    }
}
