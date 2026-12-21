use anyhow::{Context, Result};
use jiff::{
    civil::{Date, Time, Weekday},
    tz::TimeZone,
    Timestamp, ToSpan,
};
use serde::{Deserialize, Serialize};

use crate::runner::config::models::*;

impl RunnerTask {
    pub fn due_now(&self, now: Timestamp) -> bool {
        if !self.enabled {
            return false;
        }
        if !self.schedules.is_empty() {
            return self.schedules.iter().any(|schedule| schedule.due_now(now));
        }

        // If there are no schedules and repetition is Once with no next_run_at, it's manual
        if self.next_run_at.is_empty() {
            return false; // Empty schedule = Manual execution only
        }

        parse_rfc3339_utc(&self.next_run_at)
            .map(|dt| dt <= now)
            .unwrap_or(false)
    }

    pub fn schedule_summary(&self) -> String {
        if self.schedules.is_empty() {
            return match self.repetition {
                Repetition::Once => {
                    if self.next_run_at.is_empty() {
                        "Once, immediately".to_string()
                    } else {
                        format!("Once at {}", human_datetime(&self.next_run_at))
                    }
                }
                Repetition::Repeat => format!("Every {}", human_duration(self.frequency_seconds)),
            };
        }

        self.schedules
            .iter()
            .map(TaskSchedule::summary)
            .collect::<Vec<_>>()
            .join("; ")
    }

    pub fn next_run_summary(&self) -> String {
        let mut dates = Vec::new();
        if self.schedules.is_empty() {
            if !self.next_run_at.is_empty() {
                dates.push(self.next_run_at.as_str());
            }
        } else {
            for schedule in &self.schedules {
                if let Some(next) = schedule.next_run_at() {
                    dates.push(next);
                }
            }
        }

        dates
            .into_iter()
            .filter_map(|value| parse_rfc3339_utc(value).ok())
            .min()
            .map(|dt| human_datetime(&dt.to_string()))
            .unwrap_or_else(|| "Immediate".to_string())
    }
}

impl TaskSchedule {
    pub fn due_now(&self, now: Timestamp) -> bool {
        if !self.enabled() {
            return false;
        }

        match self {
            Self::Once { next_run_at, .. } => {
                if next_run_at.is_empty() {
                    true
                } else {
                    parse_rfc3339_utc(next_run_at)
                        .map(|dt| now >= dt)
                        .unwrap_or(false)
                }
            }
            Self::Interval {
                next_run_at,
                working_hours,
                start_time,
                ..
            } => {
                let is_due = if next_run_at.is_empty() {
                    true
                } else {
                    parse_rfc3339_utc(next_run_at)
                        .map(|dt| now >= dt)
                        .unwrap_or(false)
                };

                if is_due {
                    if let Some(wh) = working_hours {
                        if !is_within_working_hours(wh, now) {
                            return false;
                        }
                    }

                    if let Some(st) = start_time {
                        if !st.is_empty() {
                            if let Ok(st_time) = Time::strptime("%H:%M", st) {
                                let now_local = now.to_zoned_datetime(TimeZone::system());
                                if now_local.time() < st_time {
                                    return false;
                                }
                            }
                        }
                    }
                    true
                } else {
                    false
                }
            }
            Self::DailyTimes {
                next_run_at,
                working_hours,
                ..
            } => {
                let is_due = if next_run_at.is_empty() {
                    false
                } else {
                    parse_rfc3339_utc(next_run_at)
                        .map(|dt| now >= dt)
                        .unwrap_or(false)
                };

                if is_due {
                    if let Some(wh) = working_hours {
                        is_working_day(wh, now)
                    } else {
                        true
                    }
                } else {
                    false
                }
            }
            Self::Weekly { next_run_at, .. } | Self::Monthly { next_run_at, .. } => {
                if next_run_at.is_empty() {
                    false
                } else {
                    parse_rfc3339_utc(next_run_at)
                        .map(|dt| now >= dt)
                        .unwrap_or(false)
                }
            }
        }
    }

    pub fn enabled(&self) -> bool {
        match self {
            Self::Once { enabled, .. }
            | Self::Interval { enabled, .. }
            | Self::DailyTimes { enabled, .. }
            | Self::Weekly { enabled, .. }
            | Self::Monthly { enabled, .. } => *enabled,
        }
    }

    pub fn next_run_at(&self) -> Option<&str> {
        match self {
            Self::Once { next_run_at, .. }
            | Self::Interval { next_run_at, .. }
            | Self::DailyTimes { next_run_at, .. }
            | Self::Weekly { next_run_at, .. }
            | Self::Monthly { next_run_at, .. } => {
                if next_run_at.is_empty() {
                    None
                } else {
                    Some(next_run_at.as_str())
                }
            }
        }
    }

    pub fn summary(&self) -> String {
        match self {
            Self::Once {
                enabled,
                next_run_at,
            } => {
                let state = if *enabled { "" } else { " (disabled)" };
                if next_run_at.is_empty() {
                    format!("Once, immediately{}", state)
                } else {
                    format!("Once at {}{}", human_datetime(next_run_at), state)
                }
            }
            Self::Interval {
                enabled,
                every_seconds,
                start_time,
                ..
            } => {
                let state = if *enabled { "" } else { " (disabled)" };
                let start_info = if let Some(st) = start_time {
                    format!(" starting at {}", st)
                } else {
                    "".to_string()
                };
                format!(
                    "Every {}{}{}",
                    human_duration(*every_seconds),
                    start_info,
                    state
                )
            }
            Self::DailyTimes { enabled, times, .. } => {
                let state = if *enabled { "" } else { " (disabled)" };
                if times.is_empty() {
                    format!("Daily, no times{}", state)
                } else {
                    format!("Daily at {} local{}", times.join(", "), state)
                }
            }
            Self::Weekly {
                enabled,
                day_of_week,
                at_time,
                ..
            } => {
                let state = if *enabled { "" } else { " (disabled)" };
                let time_str = if at_time.is_empty() {
                    "default".to_string()
                } else {
                    at_time.clone()
                };
                format!("Weekly on {} at {}{}", day_of_week, time_str, state)
            }
            Self::Monthly {
                enabled,
                day_of_month,
                at_time,
                ..
            } => {
                let state = if *enabled { "" } else { " (disabled)" };
                let time_str = if at_time.is_empty() {
                    "default".to_string()
                } else {
                    at_time.clone()
                };
                format!("Monthly on day {} at {}{}", day_of_month, time_str, state)
            }
        }
    }
}

pub fn human_datetime(value: &str) -> String {
    parse_rfc3339_utc(value)
        .map(|timestamp| {
            let local = timestamp.to_zoned_datetime(TimeZone::system());
            format!(
                "{} ({})",
                local.strftime("%b %-d, %Y %-I:%M %p local"),
                relative_time(timestamp, Timestamp::now())
            )
        })
        .unwrap_or_else(|_| value.to_string())
}

pub fn is_within_working_hours(
    working_hours: &std::collections::HashMap<String, WorkingHours>,
    now: Timestamp,
) -> bool {
    let local = now.to_zoned_datetime(TimeZone::system());
    let current_day_idx = local.date().weekday().to_monday_zero_offset() as u32;
    let current_time = local.time();

    let parse_day = |day: &str| -> Option<u32> {
        match day {
            "Mon" | "Monday" | "mon" => Some(0),
            "Tue" | "Tuesday" | "tue" => Some(1),
            "Wed" | "Wednesday" | "wed" => Some(2),
            "Thu" | "Thursday" | "thu" => Some(3),
            "Fri" | "Friday" | "fri" => Some(4),
            "Sat" | "Saturday" | "sat" => Some(5),
            "Sun" | "Sunday" | "sun" => Some(6),
            _ => None,
        }
    };

    let weekday_str = match local.date().weekday() {
        Weekday::Monday => "Mon",
        Weekday::Tuesday => "Tue",
        Weekday::Wednesday => "Wed",
        Weekday::Thursday => "Thu",
        Weekday::Friday => "Fri",
        Weekday::Saturday => "Sat",
        Weekday::Sunday => "Sun",
    };

    let mut matched_hours = None;
    for (days_str, hours) in working_hours {
        let parts: Vec<&str> = days_str.split('-').map(str::trim).collect();
        let is_match = if parts.len() == 2 {
            match (parse_day(parts[0]), parse_day(parts[1])) {
                (Some(start), Some(end)) if start <= end => {
                    current_day_idx >= start && current_day_idx <= end
                }
                (Some(start), Some(end)) => current_day_idx >= start || current_day_idx <= end,
                _ => false,
            }
        } else {
            days_str == weekday_str || parse_day(days_str) == Some(current_day_idx)
        };
        if is_match {
            matched_hours = Some(hours);
            break;
        }
    }

    if let Some(hours) = matched_hours {
        if let (Ok(start), Ok(end)) = (
            Time::strptime("%H:%M", &hours.start),
            Time::strptime("%H:%M", &hours.end),
        ) {
            if start <= end {
                return current_time >= start && current_time <= end;
            }
            return current_time >= start || current_time <= end;
        }
        return false;
    }
    working_hours.is_empty()
}

pub fn next_working_time(
    working_hours: &std::collections::HashMap<String, WorkingHours>,
    now: Timestamp,
) -> Timestamp {
    if is_within_working_hours(working_hours, now) {
        return now;
    }
    let mut candidate = now;
    for _ in 0..(14 * 24 * 60) {
        candidate += 1.minute();
        if is_within_working_hours(working_hours, candidate) {
            return candidate;
        }
    }
    now
}

pub fn human_duration(seconds: u64) -> String {
    if seconds == 0 {
        return "0 seconds".to_string();
    }

    let units = [
        ("day", 86_400),
        ("hour", 3_600),
        ("minute", 60),
        ("second", 1),
    ];
    let mut remaining = seconds;
    let mut parts = Vec::new();

    for (name, unit_seconds) in units {
        let count = remaining / unit_seconds;
        if count > 0 {
            parts.push(format!(
                "{} {}{}",
                count,
                name,
                if count == 1 { "" } else { "s" }
            ));
            remaining %= unit_seconds;
        }
        if parts.len() == 2 {
            break;
        }
    }

    parts.join(" ")
}

pub fn relative_time(value: Timestamp, now: Timestamp) -> String {
    let seconds = now.as_second().saturating_sub(value.as_second());
    if seconds.unsigned_abs() < 60 {
        return if seconds >= 0 {
            "just now".to_string()
        } else {
            "in less than 1 minute".to_string()
        };
    }
    let label = human_duration(seconds.unsigned_abs());
    if seconds >= 0 {
        format!("{} ago", label)
    } else {
        format!("in {}", label)
    }
}

pub fn parse_rfc3339_utc(value: &str) -> Result<Timestamp> {
    value
        .parse::<Timestamp>()
        .with_context(|| format!("Invalid RFC3339 timestamp '{}'", value))
}

pub fn next_daily_run_after(
    times: &[String],
    now: Timestamp,
    working_hours: Option<&std::collections::HashMap<String, WorkingHours>>,
) -> Result<String> {
    let today = now.to_zoned_datetime(TimeZone::system()).date();
    let mut candidates = Vec::new();
    for raw in times {
        let time = Time::strptime("%H:%M", raw.trim())
            .with_context(|| format!("Invalid daily time '{}'. Use HH:MM", raw))?;
        for day_offset in 0_i64..14 {
            let date = today.checked_add(day_offset.days())?;
            let candidate = time
                .to_datetime(date)
                .to_zoned_datetime(TimeZone::system())
                .with_context(|| format!("Local time '{}' could not be resolved", raw))?
                .timestamp();
            if candidate > now && working_hours.is_none_or(|hours| is_working_day(hours, candidate))
            {
                candidates.push(candidate);
                break;
            }
        }
    }
    candidates
        .into_iter()
        .min()
        .map(|timestamp| timestamp.to_string())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "daily_times schedule requires at least one HH:MM time that falls on a working day"
            )
        })
}

pub fn is_working_day(
    working_hours: &std::collections::HashMap<String, WorkingHours>,
    now: Timestamp,
) -> bool {
    let local = now.to_zoned_datetime(TimeZone::system());
    let current_day_idx = local.date().weekday().to_monday_zero_offset() as u32;
    let parse_day = |day: &str| -> Option<u32> {
        match day {
            "Mon" | "Monday" | "mon" => Some(0),
            "Tue" | "Tuesday" | "tue" => Some(1),
            "Wed" | "Wednesday" | "wed" => Some(2),
            "Thu" | "Thursday" | "thu" => Some(3),
            "Fri" | "Friday" | "fri" => Some(4),
            "Sat" | "Saturday" | "sat" => Some(5),
            "Sun" | "Sunday" | "sun" => Some(6),
            _ => None,
        }
    };
    let weekday_str = match local.date().weekday() {
        Weekday::Monday => "Mon",
        Weekday::Tuesday => "Tue",
        Weekday::Wednesday => "Wed",
        Weekday::Thursday => "Thu",
        Weekday::Friday => "Fri",
        Weekday::Saturday => "Sat",
        Weekday::Sunday => "Sun",
    };
    for days_str in working_hours.keys() {
        let parts: Vec<&str> = days_str.split('-').map(str::trim).collect();
        let matches = if parts.len() == 2 {
            match (parse_day(parts[0]), parse_day(parts[1])) {
                (Some(start), Some(end)) if start <= end => {
                    current_day_idx >= start && current_day_idx <= end
                }
                (Some(start), Some(end)) => current_day_idx >= start || current_day_idx <= end,
                _ => false,
            }
        } else {
            days_str == weekday_str || parse_day(days_str) == Some(current_day_idx)
        };
        if matches {
            return true;
        }
    }
    working_hours.is_empty()
}

pub fn next_weekly_run_after(
    day_of_week: &str,
    at_time: &str,
    now: Timestamp,
    working_hours: Option<&std::collections::HashMap<String, WorkingHours>>,
) -> Result<String> {
    let target_weekday = match day_of_week.trim().to_lowercase().as_str() {
        "sunday" | "sun" | "0" => Weekday::Sunday,
        "monday" | "mon" | "1" => Weekday::Monday,
        "tuesday" | "tue" | "2" => Weekday::Tuesday,
        "wednesday" | "wed" | "3" => Weekday::Wednesday,
        "thursday" | "thu" | "4" => Weekday::Thursday,
        "friday" | "fri" | "5" => Weekday::Friday,
        "saturday" | "sat" | "6" => Weekday::Saturday,
        _ => anyhow::bail!(
            "Invalid day of week '{}'. Use monday-sunday (or mon-sun, 0-6)",
            day_of_week
        ),
    };
    let today = now.to_zoned_datetime(TimeZone::system()).date();
    let current_weekday = today.weekday().to_monday_zero_offset() as i64;
    let target_offset = target_weekday.to_monday_zero_offset() as i64;
    let days_until_target = (target_offset - current_weekday + 7) % 7;
    let time = if at_time.is_empty() {
        Time::new(0, 0, 0, 0)?
    } else {
        Time::strptime("%H:%M", at_time.trim())
            .with_context(|| format!("Invalid weekly time '{}'. Use HH:MM", at_time))?
    };
    for week_offset in 0_i64..52 {
        let offset = days_until_target + week_offset * 7;
        let date = today.checked_add(offset.days())?;
        let candidate = time
            .to_datetime(date)
            .to_zoned_datetime(TimeZone::system())?
            .timestamp();
        if candidate > now && working_hours.is_none_or(|hours| is_working_day(hours, candidate)) {
            return Ok(candidate.to_string());
        }
    }
    anyhow::bail!("Could not resolve weekly schedule time on a valid working day")
}

pub fn next_monthly_run_after(
    day_of_month: u32,
    at_time: &str,
    now: Timestamp,
    working_hours: Option<&std::collections::HashMap<String, WorkingHours>>,
) -> Result<String> {
    let today = now.to_zoned_datetime(TimeZone::system()).date();
    let current_year = today.year() as i32;
    let current_month = today.month() as u32;
    let time = if at_time.is_empty() {
        Time::new(0, 0, 0, 0)?
    } else {
        Time::strptime("%H:%M", at_time.trim())
            .with_context(|| format!("Invalid monthly time '{}'. Use HH:MM", at_time))?
    };
    for month_offset in 0..12_u32 {
        let absolute_month = current_month - 1 + month_offset;
        let year = current_year + (absolute_month / 12) as i32;
        let month = absolute_month % 12 + 1;
        let day = day_of_month.min(days_in_month(year, month));
        let date = Date::new(year as i16, month as i8, day as i8)
            .with_context(|| format!("Invalid date for month {}-{}", year, month))?;
        let candidate = time
            .to_datetime(date)
            .to_zoned_datetime(TimeZone::system())?
            .timestamp();
        if candidate > now && working_hours.is_none_or(|hours| is_working_day(hours, candidate)) {
            return Ok(candidate.to_string());
        }
    }
    anyhow::bail!("Could not find a valid monthly schedule date on a valid working day")
}

pub fn quarter_start_month(month: u32) -> u32 {
    match month {
        1..=3 => 1,
        4..=6 => 4,
        7..=9 => 7,
        10..=12 => 10,
        _ => 1,
    }
}

pub fn quarter_end_month(month: u32) -> u32 {
    match month {
        1..=3 => 3,
        4..=6 => 6,
        7..=9 => 9,
        10..=12 => 12,
        _ => 12,
    }
}

/// Generates execution periods according to the specified `PeriodMode`.
///
/// Converts resolved `start_date` and `end_date` into concrete `ExecutionPeriod`s.
pub fn generate_execution_periods(
    mode: PeriodMode,
    start_date: Date,
    end_date: Date,
) -> Vec<ExecutionPeriod> {
    if start_date > end_date && mode == PeriodMode::Custom {
        return vec![ExecutionPeriod {
            start_date,
            end_date,
        }];
    }
    match mode {
        PeriodMode::Custom => vec![ExecutionPeriod {
            start_date,
            end_date,
        }],
        PeriodMode::Daily => {
            let mut periods = Vec::new();
            let mut current = start_date;
            while current <= end_date {
                periods.push(ExecutionPeriod {
                    start_date: current,
                    end_date: current,
                });
                let Ok(next) = current.checked_add(1.day()) else {
                    break;
                };
                current = next;
            }
            periods
        }
        PeriodMode::Monthly => {
            let mut periods = Vec::new();
            let mut year = start_date.year() as i32;
            let mut month = start_date.month() as u32;
            loop {
                let first = Date::new(year as i16, month as i8, 1).expect("valid month start");
                let last = Date::new(year as i16, month as i8, days_in_month(year, month) as i8)
                    .expect("valid month end");
                periods.push(ExecutionPeriod {
                    start_date: first,
                    end_date: last,
                });
                if year > end_date.year() as i32
                    || (year == end_date.year() as i32 && month >= end_date.month() as u32)
                {
                    break;
                }
                if month == 12 {
                    year += 1;
                    month = 1;
                } else {
                    month += 1;
                }
            }
            periods
        }
        PeriodMode::Quarterly => {
            let mut periods = Vec::new();
            let mut year = start_date.year() as i32;
            let mut quarter_month = quarter_start_month(start_date.month() as u32);
            let end_year = end_date.year() as i32;
            let end_quarter_month = quarter_end_month(end_date.month() as u32);
            loop {
                let quarter_end = quarter_end_month(quarter_month);
                let first =
                    Date::new(year as i16, quarter_month as i8, 1).expect("valid quarter start");
                let last = Date::new(
                    year as i16,
                    quarter_end as i8,
                    days_in_month(year, quarter_end) as i8,
                )
                .expect("valid quarter end");
                periods.push(ExecutionPeriod {
                    start_date: first,
                    end_date: last,
                });
                if year > end_year || (year == end_year && quarter_end >= end_quarter_month) {
                    break;
                }
                if quarter_month >= 10 {
                    year += 1;
                    quarter_month = 1;
                } else {
                    quarter_month += 3;
                }
            }
            periods
        }
        PeriodMode::AMonth => {
            let month = start_date.month() as u32;
            let mut periods = Vec::new();
            for year in start_date.year() as i32..=end_date.year() as i32 {
                let first = Date::new(year as i16, month as i8, 1).expect("valid month start");
                let last = Date::new(year as i16, month as i8, days_in_month(year, month) as i8)
                    .expect("valid month end");
                periods.push(ExecutionPeriod {
                    start_date: first,
                    end_date: last,
                });
            }
            periods
        }
        PeriodMode::AQuarter => {
            let quarter_start = quarter_start_month(start_date.month() as u32);
            let quarter_end = quarter_end_month(start_date.month() as u32);
            let mut periods = Vec::new();
            for year in start_date.year() as i32..=end_date.year() as i32 {
                let first =
                    Date::new(year as i16, quarter_start as i8, 1).expect("valid quarter start");
                let last = Date::new(
                    year as i16,
                    quarter_end as i8,
                    days_in_month(year, quarter_end) as i8,
                )
                .expect("valid quarter end");
                periods.push(ExecutionPeriod {
                    start_date: first,
                    end_date: last,
                });
            }
            periods
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionOccurrence {
    pub period: ExecutionPeriod,
    pub scheduled_at: Timestamp,
}

pub fn resolve_and_generate_execution_periods(
    mode: PeriodMode,
    start_date_str: Option<&str>,
    end_date_str: Option<&str>,
    now: Timestamp,
) -> Result<Vec<ExecutionPeriod>> {
    let base_now = now.to_zoned_datetime(TimeZone::system()).date();
    let base_now_str = base_now.strftime("%Y-%m-%d").to_string();
    let start_str = start_date_str.unwrap_or("today");
    let raw_start_date =
        crate::utils::parse_flexible_date_with_base(start_str, Some(&base_now_str))
            .ok_or_else(|| anyhow::anyhow!("Invalid start date expression '{}'", start_str))?;
    let raw_start_fmt = raw_start_date.strftime("%Y-%m-%d").to_string();
    let raw_end_date = if let Some(end_expression) = end_date_str {
        if end_expression.trim().eq_ignore_ascii_case("next week") {
            raw_start_date.checked_add(6.days())?
        } else {
            crate::utils::parse_flexible_date_with_base(end_expression, Some(&raw_start_fmt))
                .ok_or_else(|| {
                    anyhow::anyhow!("Invalid end date expression '{}'", end_expression)
                })?
        }
    } else {
        raw_start_date
    };
    if raw_start_date > raw_end_date {
        anyhow::bail!(
            "Invalid date range: start date ({}) is after end date ({})",
            raw_start_date,
            raw_end_date
        );
    }
    Ok(generate_execution_periods(
        mode,
        raw_start_date,
        raw_end_date,
    ))
}

/// Resolve an app's report periods for a specific execution timestamp.
/// Both live execution and preview use this entry point so relative date
/// expressions have identical semantics.
pub fn resolve_app_periods_at(
    app_spec: &ExternalAppSpec,
    execution_at: Timestamp,
) -> Result<Vec<ExecutionPeriod>> {
    let end_expression = app_spec.end_date.as_deref().unwrap_or("");
    let normalized_end = end_expression.trim().to_ascii_lowercase();
    if matches!(normalized_end.as_str(), "today" | "yesterday" | "tomorrow") {
        let local_date = execution_at.to_zoned_datetime(TimeZone::system()).date();
        let offset = match normalized_end.as_str() {
            "yesterday" => -1,
            "tomorrow" => 1,
            _ => 0,
        };
        let resolved_end = local_date.checked_add((offset as i64).days())?;
        let resolved_end = resolved_end.strftime("%Y-%m-%d").to_string();
        return resolve_and_generate_execution_periods(
            app_spec.period_mode,
            app_spec.start_date.as_deref(),
            Some(&resolved_end),
            execution_at,
        );
    }
    resolve_and_generate_execution_periods(
        app_spec.period_mode,
        app_spec.start_date.as_deref(),
        app_spec.end_date.as_deref(),
        execution_at,
    )
}

fn period_for_scheduled_execution(
    app_spec: &ExternalAppSpec,
    scheduled_at: Timestamp,
    period_index: usize,
    fallback: &ExecutionPeriod,
) -> Result<ExecutionPeriod> {
    let periods = resolve_app_periods_at(app_spec, scheduled_at)?;
    Ok(periods
        .get(period_index)
        .or_else(|| periods.last())
        .cloned()
        .unwrap_or_else(|| fallback.clone()))
}

pub fn generate_upcoming_executions_for_app(
    task: &RunnerTask,
    app_spec: &ExternalAppSpec,
    now: Timestamp,
    limit: usize,
) -> Result<Vec<ExecutionOccurrence>> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let periods = resolve_and_generate_execution_periods(
        app_spec.period_mode,
        app_spec.start_date.as_deref(),
        app_spec.end_date.as_deref(),
        now,
    )?;
    let mut results = Vec::new();
    let period_count = periods.len();

    for (period_index, period) in periods.into_iter().enumerate() {
        let period_start = period
            .start_date
            .at(0, 0, 0, 0)
            .to_zoned_datetime(TimeZone::system())?
            .timestamp();
        let period_end = period
            .end_date
            .at(23, 59, 59, 0)
            .to_zoned_datetime(TimeZone::system())?
            .timestamp();

        if task.schedules.is_empty() && period_end < now {
            continue;
        }
        let effective_end = if period_index + 1 == period_count {
            period_end.max(
                now.to_zoned_datetime(TimeZone::system())
                    .checked_add((365_i64 * 5).days())?
                    .timestamp(),
            )
        } else {
            period_end
        };
        if effective_end < now {
            continue;
        }

        if task.schedules.is_empty() {
            results.push(ExecutionOccurrence {
                period,
                scheduled_at: period_start.max(now),
            });
            if results.len() >= limit {
                break;
            }
            continue;
        }

        for schedule in &task.schedules {
            if !schedule.enabled() {
                continue;
            }
            match schedule {
                TaskSchedule::Once { next_run_at, .. } => {
                    let scheduled = if next_run_at.is_empty() {
                        period_start
                    } else {
                        parse_rfc3339_utc(next_run_at).unwrap_or(period_start)
                    };
                    if scheduled >= now && scheduled >= period_start && scheduled <= effective_end {
                        results.push(ExecutionOccurrence {
                            period: period_for_scheduled_execution(
                                app_spec,
                                scheduled,
                                period_index,
                                &period,
                            )?,
                            scheduled_at: scheduled,
                        });
                        if results.len() >= limit {
                            return Ok(results);
                        }
                    }
                }
                TaskSchedule::Interval {
                    every_seconds,
                    working_hours,
                    start_time,
                    ..
                } => {
                    let interval = (*every_seconds).max(1) as i64;
                    let mut cursor = period_start.max(now);
                    if let Some(start) = start_time
                        .as_deref()
                        .filter(|value| !value.trim().is_empty())
                    {
                        if let Ok(start_time) = Time::strptime("%H:%M", start.trim()) {
                            let local_date = cursor.to_zoned_datetime(TimeZone::system()).date();
                            let start_at = start_time
                                .to_datetime(local_date)
                                .to_zoned_datetime(TimeZone::system())?
                                .timestamp();
                            if start_at > cursor {
                                cursor = start_at;
                            } else {
                                let elapsed =
                                    cursor.as_second().saturating_sub(start_at.as_second());
                                let remainder = elapsed % interval;
                                if remainder != 0 {
                                    cursor += (interval - remainder).seconds();
                                }
                            }
                        }
                    }
                    let mut steps = 0;
                    while cursor <= effective_end && results.len() < limit && steps < 1000 {
                        steps += 1;
                        let in_hours = working_hours
                            .as_ref()
                            .is_none_or(|hours| is_within_working_hours(hours, cursor));
                        if in_hours && cursor >= now {
                            results.push(ExecutionOccurrence {
                                period: period_for_scheduled_execution(
                                    app_spec,
                                    cursor,
                                    period_index,
                                    &period,
                                )?,
                                scheduled_at: cursor,
                            });
                        }
                        cursor += interval.seconds();
                        if let Some(hours) = working_hours {
                            if !is_within_working_hours(hours, cursor) {
                                cursor = next_working_time(hours, cursor);
                            }
                        }
                    }
                }
                TaskSchedule::DailyTimes {
                    times,
                    working_hours,
                    ..
                } => {
                    let mut date = period.start_date;
                    let end_date = effective_end.to_zoned_datetime(TimeZone::system()).date();
                    while date <= end_date && results.len() < limit {
                        for raw_time in times {
                            if let Ok(time) = Time::strptime("%H:%M", raw_time.trim()) {
                                let scheduled = time
                                    .to_datetime(date)
                                    .to_zoned_datetime(TimeZone::system())?
                                    .timestamp();
                                if scheduled >= now
                                    && scheduled >= period_start
                                    && scheduled <= effective_end
                                {
                                    let in_day = working_hours
                                        .as_ref()
                                        .is_none_or(|hours| is_working_day(hours, scheduled));
                                    if in_day {
                                        results.push(ExecutionOccurrence {
                                            period: period_for_scheduled_execution(
                                                app_spec,
                                                scheduled,
                                                period_index,
                                                &period,
                                            )?,
                                            scheduled_at: scheduled,
                                        });
                                        if results.len() >= limit {
                                            return Ok(results);
                                        }
                                    }
                                }
                            }
                        }
                        date = date.checked_add(1.day())?;
                    }
                }
                TaskSchedule::Weekly {
                    day_of_week,
                    at_time,
                    working_hours,
                    ..
                } => {
                    let mut date = period.start_date;
                    let end_date = effective_end.to_zoned_datetime(TimeZone::system()).date();
                    let target = match day_of_week.trim().to_lowercase().as_str() {
                        "sunday" | "sun" | "0" => Weekday::Sunday,
                        "monday" | "mon" | "1" => Weekday::Monday,
                        "tuesday" | "tue" | "2" => Weekday::Tuesday,
                        "wednesday" | "wed" | "3" => Weekday::Wednesday,
                        "thursday" | "thu" | "4" => Weekday::Thursday,
                        "friday" | "fri" | "5" => Weekday::Friday,
                        "saturday" | "sat" | "6" => Weekday::Saturday,
                        _ => Weekday::Monday,
                    };
                    let time = if at_time.is_empty() {
                        Time::new(0, 0, 0, 0)?
                    } else {
                        Time::strptime("%H:%M", at_time.trim()).unwrap_or(Time::new(0, 0, 0, 0)?)
                    };
                    while date <= end_date && results.len() < limit {
                        if date.weekday() == target {
                            let scheduled = time
                                .to_datetime(date)
                                .to_zoned_datetime(TimeZone::system())?
                                .timestamp();
                            if scheduled >= now
                                && scheduled >= period_start
                                && scheduled <= effective_end
                            {
                                let in_day = working_hours
                                    .as_ref()
                                    .is_none_or(|hours| is_working_day(hours, scheduled));
                                if in_day {
                                    results.push(ExecutionOccurrence {
                                        period: period_for_scheduled_execution(
                                            app_spec,
                                            scheduled,
                                            period_index,
                                            &period,
                                        )?,
                                        scheduled_at: scheduled,
                                    });
                                    if results.len() >= limit {
                                        return Ok(results);
                                    }
                                }
                            }
                        }
                        date = date.checked_add(1.day())?;
                    }
                }
                TaskSchedule::Monthly {
                    day_of_month,
                    at_time,
                    working_hours,
                    ..
                } => {
                    let mut year = period.start_date.year() as i32;
                    let mut month = period.start_date.month() as u32;
                    let end_date = effective_end.to_zoned_datetime(TimeZone::system()).date();
                    let time = if at_time.is_empty() {
                        Time::new(0, 0, 0, 0)?
                    } else {
                        Time::strptime("%H:%M", at_time.trim()).unwrap_or(Time::new(0, 0, 0, 0)?)
                    };
                    loop {
                        let day = (*day_of_month).min(days_in_month(year, month));
                        let date = Date::new(year as i16, month as i8, day as i8)?;
                        if date >= period.start_date && date <= end_date {
                            let scheduled = time
                                .to_datetime(date)
                                .to_zoned_datetime(TimeZone::system())?
                                .timestamp();
                            if scheduled >= now
                                && scheduled >= period_start
                                && scheduled <= effective_end
                            {
                                let in_day = working_hours
                                    .as_ref()
                                    .is_none_or(|hours| is_working_day(hours, scheduled));
                                if in_day {
                                    results.push(ExecutionOccurrence {
                                        period: period_for_scheduled_execution(
                                            app_spec,
                                            scheduled,
                                            period_index,
                                            &period,
                                        )?,
                                        scheduled_at: scheduled,
                                    });
                                    if results.len() >= limit {
                                        return Ok(results);
                                    }
                                }
                            }
                        }
                        if year > end_date.year() as i32
                            || (year == end_date.year() as i32 && month >= end_date.month() as u32)
                        {
                            break;
                        }
                        if month == 12 {
                            year += 1;
                            month = 1;
                        } else {
                            month += 1;
                        }
                    }
                }
            }
        }
    }
    results.sort_by_key(|occurrence| occurrence.scheduled_at);
    results.dedup_by_key(|occurrence| (occurrence.period.clone(), occurrence.scheduled_at));
    results.truncate(limit);
    Ok(results)
}

pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0) {
                29
            } else {
                28
            }
        }
        _ => 31,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_execution_periods() {
        use jiff::civil::Date;

        let jan15 = Date::new(2026, 1, 15).unwrap();
        let sep10 = Date::new(2026, 9, 10).unwrap();

        // 1. Custom mode
        let custom = generate_execution_periods(PeriodMode::Custom, jan15, sep10);
        assert_eq!(custom.len(), 1);
        assert_eq!(custom[0].start_date, jan15);
        assert_eq!(custom[0].end_date, sep10);

        // 2. Monthly mode (Jan 15 to Sep 10 => 9 full months)
        let monthly = generate_execution_periods(PeriodMode::Monthly, jan15, sep10);
        assert_eq!(monthly.len(), 9);
        assert_eq!(monthly[0].start_date, Date::new(2026, 1, 1).unwrap());
        assert_eq!(monthly[0].end_date, Date::new(2026, 1, 31).unwrap());
        assert_eq!(monthly[1].start_date, Date::new(2026, 2, 1).unwrap());
        assert_eq!(monthly[1].end_date, Date::new(2026, 2, 28).unwrap());
        assert_eq!(monthly[8].start_date, Date::new(2026, 9, 1).unwrap());
        assert_eq!(monthly[8].end_date, Date::new(2026, 9, 30).unwrap());

        // Single day monthly
        let sep1 = Date::new(2026, 9, 1).unwrap();
        let single_m = generate_execution_periods(PeriodMode::Monthly, sep1, sep1);
        assert_eq!(single_m.len(), 1);
        assert_eq!(single_m[0].start_date, Date::new(2026, 9, 1).unwrap());
        assert_eq!(single_m[0].end_date, Date::new(2026, 9, 30).unwrap());

        // 3. Quarterly mode (Feb 15 to Aug 10 => Q1, Q2, Q3)
        let feb15 = Date::new(2026, 2, 15).unwrap();
        let aug10 = Date::new(2026, 8, 10).unwrap();
        let quarterly = generate_execution_periods(PeriodMode::Quarterly, feb15, aug10);
        assert_eq!(quarterly.len(), 3);
        assert_eq!(quarterly[0].start_date, Date::new(2026, 1, 1).unwrap());
        assert_eq!(quarterly[0].end_date, Date::new(2026, 3, 31).unwrap());
        assert_eq!(quarterly[1].start_date, Date::new(2026, 4, 1).unwrap());
        assert_eq!(quarterly[1].end_date, Date::new(2026, 6, 30).unwrap());
        assert_eq!(quarterly[2].start_date, Date::new(2026, 7, 1).unwrap());
        assert_eq!(quarterly[2].end_date, Date::new(2026, 9, 30).unwrap());

        // 4. A Month mode (Sep 15, 2022 to Sep 20, 2026)
        let start_2022 = Date::new(2022, 9, 15).unwrap();
        let end_2026 = Date::new(2026, 9, 20).unwrap();
        let a_month = generate_execution_periods(PeriodMode::AMonth, start_2022, end_2026);
        assert_eq!(a_month.len(), 5);
        for (i, yr) in (2022..=2026).enumerate() {
            assert_eq!(a_month[i].start_date, Date::new(yr as i16, 9, 1).unwrap());
            assert_eq!(a_month[i].end_date, Date::new(yr as i16, 9, 30).unwrap());
        }

        // 5. A Quarter mode (Aug 15, 2022 to Sep 20, 2026 => Q3 for every year)
        let start_q3 = Date::new(2022, 8, 15).unwrap();
        let a_quarter = generate_execution_periods(PeriodMode::AQuarter, start_q3, end_2026);
        assert_eq!(a_quarter.len(), 5);
        for (i, yr) in (2022..=2026).enumerate() {
            assert_eq!(a_quarter[i].start_date, Date::new(yr as i16, 7, 1).unwrap());
            assert_eq!(a_quarter[i].end_date, Date::new(yr as i16, 9, 30).unwrap());
        }

        // 6. Leap year February test
        let feb_leap_start = Date::new(2024, 2, 10).unwrap();
        let feb_leap_end = Date::new(2024, 2, 20).unwrap();
        let leap_m = generate_execution_periods(PeriodMode::Monthly, feb_leap_start, feb_leap_end);
        assert_eq!(leap_m.len(), 1);
        assert_eq!(leap_m[0].end_date, Date::new(2024, 2, 29).unwrap());
    }

    #[test]
    fn test_generate_upcoming_executions_limit_and_bounded() {
        use jiff::Timestamp;

        let now = "2026-01-01T10:00:00Z".parse::<Timestamp>().unwrap();
        let task = RunnerTask {
            id: "t1".to_string(),
            name: "Interval Task".to_string(),
            enabled: true,
            repetition: Repetition::Repeat,
            frequency_seconds: 3600,
            next_run_at: String::new(),
            schedules: vec![TaskSchedule::Interval {
                enabled: true,
                every_seconds: 3600,
                next_run_at: String::new(),
                working_hours: None,
                working_hours_profile_id: None,
                start_time: None,
            }],
            steps: vec![TaskStep {
                name: None,
                mode: ExecutionMode::Sequential,
                actions: vec![ActionSpec::ExternalApp(ExternalAppSpec {
                    app_id: "test_app".to_string(),
                    args: std::collections::HashMap::new(),
                    period_mode: PeriodMode::Monthly,
                    start_date: Some("2026-01-01".to_string()),
                    end_date: Some("2026-12-31".to_string()),
                    start_date_arg: None,
                    end_date_arg: None,
                })],
            }],
            post_run_steps: vec![],
            last_run_at: String::new(),
            last_status: String::new(),
            timeout_seconds: 0,
        };

        let app_spec = match &task.steps[0].actions[0] {
            ActionSpec::ExternalApp(s) => s.clone(),
            _ => panic!(),
        };
        let occurrences = generate_upcoming_executions_for_app(&task, &app_spec, now, 10).unwrap();
        assert_eq!(occurrences.len(), 10);
        assert_eq!(occurrences[0].scheduled_at, now);
        assert_eq!(occurrences[1].scheduled_at, now + 1.hour());

        // Historical date test (0 results)
        let past_task = RunnerTask {
            id: "t2".to_string(),
            name: "Past Task".to_string(),
            enabled: true,
            repetition: Repetition::Once,
            frequency_seconds: 0,
            next_run_at: String::new(),
            schedules: vec![],
            steps: vec![TaskStep {
                name: None,
                mode: ExecutionMode::Sequential,
                actions: vec![ActionSpec::ExternalApp(ExternalAppSpec {
                    app_id: "test_app".to_string(),
                    args: std::collections::HashMap::new(),
                    period_mode: PeriodMode::Custom,
                    start_date: Some("2020-01-01".to_string()),
                    end_date: Some("2020-01-05".to_string()),
                    start_date_arg: None,
                    end_date_arg: None,
                })],
            }],
            post_run_steps: vec![],
            last_run_at: String::new(),
            last_status: String::new(),
            timeout_seconds: 0,
        };

        let past_app_spec = match &past_task.steps[0].actions[0] {
            ActionSpec::ExternalApp(s) => s.clone(),
            _ => panic!(),
        };
        let past_occurrences =
            generate_upcoming_executions_for_app(&past_task, &past_app_spec, now, 10).unwrap();
        assert!(past_occurrences.is_empty());
    }

    #[test]
    fn human_duration_uses_largest_units() {
        assert_eq!(human_duration(3_660), "1 hour 1 minute");
        assert_eq!(human_duration(86_400), "1 day");
    }

    #[test]
    fn test_next_daily_run_after() {
        use jiff::Timestamp;

        // Base date: 2024-01-01 12:00:00 UTC
        let base_now = "2024-01-01T12:00:00Z".parse::<Timestamp>().unwrap();

        // 1. Same day, future time
        let times = vec!["15:00".to_string()];
        let res = next_daily_run_after(&times, base_now, None).unwrap();
        let dt = parse_rfc3339_utc(&res).unwrap();
        // It should be strictly after base_now
        assert!(dt > base_now);

        // 2. Same day, past time (should wrap to next day)
        let times = vec!["10:00".to_string()];
        let res = next_daily_run_after(&times, base_now, None).unwrap();
        let dt2 = parse_rfc3339_utc(&res).unwrap();
        assert!(dt2 > base_now);

        // 3. Multiple times, picks the earliest valid one
        let times = vec![
            "10:00".to_string(),
            "15:00".to_string(),
            "18:00".to_string(),
        ];
        let res = next_daily_run_after(&times, base_now, None).unwrap();
        let dt3 = parse_rfc3339_utc(&res).unwrap();
        assert!(dt3 > base_now);
        assert!(dt3 <= dt);

        // 4. Empty times array
        let empty_times: Vec<String> = vec![];
        assert!(next_daily_run_after(&empty_times, base_now, None).is_err());

        // 5. Invalid time formats
        let invalid_times = vec!["25:00".to_string()];
        assert!(next_daily_run_after(&invalid_times, base_now, None).is_err());

        let invalid_format = vec!["3 PM".to_string()];
        assert!(next_daily_run_after(&invalid_format, base_now, None).is_err());
    }

    #[test]
    fn test_next_weekly_run_after() {
        use jiff::Timestamp;

        // Base date: Monday 2024-01-01 12:00:00 UTC
        let base_now = "2024-01-01T12:00:00Z".parse::<Timestamp>().unwrap();

        // 1. Same day, future time
        let res = next_weekly_run_after("Monday", "15:00", base_now, None).unwrap();
        let dt = parse_rfc3339_utc(&res).unwrap();
        assert_eq!(dt.to_zoned_datetime(TimeZone::system()).year(), 2024);
        assert_eq!(dt.to_zoned_datetime(TimeZone::system()).month(), 1);
        assert_eq!(dt.to_zoned_datetime(TimeZone::system()).day(), 1);
        assert!(dt > base_now);

        // 2. Same day, past time (should wrap to next week)
        let res = next_weekly_run_after("Monday", "10:00", base_now, None).unwrap();
        let dt = parse_rfc3339_utc(&res).unwrap();
        assert!(dt > base_now);
        let diff = dt.as_second() - base_now.as_second();
        assert!(diff >= 6 * 86_400);

        // 3. Different day formats
        assert!(next_weekly_run_after("mon", "10:00", base_now, None).is_ok());
        assert!(next_weekly_run_after("1", "10:00", base_now, None).is_ok());
        assert!(next_weekly_run_after("monday", "10:00", base_now, None).is_ok());

        // 4. Later in the week
        let res = next_weekly_run_after("Wednesday", "12:00", base_now, None).unwrap();
        let dt = parse_rfc3339_utc(&res).unwrap();
        assert_eq!(
            dt.to_zoned_datetime(TimeZone::system()).date().weekday(),
            Weekday::Wednesday
        );

        // 5. Earlier in the week (should wrap)
        let res = next_weekly_run_after("Sunday", "12:00", base_now, None).unwrap();
        let dt = parse_rfc3339_utc(&res).unwrap();
        assert_eq!(
            dt.to_zoned_datetime(TimeZone::system()).date().weekday(),
            Weekday::Sunday
        );
        assert!(dt > base_now);

        // 6. Invalid inputs
        assert!(next_weekly_run_after("InvalidDay", "12:00", base_now, None).is_err());
        assert!(next_weekly_run_after("Monday", "25:00", base_now, None).is_err());
        assert!(next_weekly_run_after("Monday", "not-a-time", base_now, None).is_err());

        // 7. Empty time (should default to 00:00)
        let res = next_weekly_run_after("Tuesday", "", base_now, None).unwrap();
        let dt = parse_rfc3339_utc(&res).unwrap();
        assert_eq!(
            dt.to_zoned_datetime(TimeZone::system()).date().weekday(),
            Weekday::Tuesday
        );
    }

    #[test]
    fn test_relative_time() {
        use jiff::Timestamp;
        let now = "2024-01-01T12:00:00Z".parse::<Timestamp>().unwrap();

        // 1. just now (past, < 60s)
        assert_eq!(relative_time(now, now), "just now");
        assert_eq!(relative_time(now - (59).seconds(), now), "just now");

        // 2. in less than 1 minute (future, < 60s)
        assert_eq!(
            relative_time(now + (1).seconds(), now),
            "in less than 1 minute"
        );
        assert_eq!(
            relative_time(now + (59).seconds(), now),
            "in less than 1 minute"
        );

        // 3. past, >= 60s
        assert_eq!(relative_time(now - (60).seconds(), now), "1 minute ago");
        assert_eq!(
            relative_time(now - (119).seconds(), now),
            "1 minute 59 seconds ago"
        );
        assert_eq!(relative_time(now - (120).seconds(), now), "2 minutes ago");
        assert_eq!(relative_time(now - (3600).seconds(), now), "1 hour ago");
        assert_eq!(relative_time(now - (7200).seconds(), now), "2 hours ago");
        assert_eq!(relative_time(now - (86400).seconds(), now), "1 day ago");
        assert_eq!(relative_time(now - (172800).seconds(), now), "2 days ago");

        // 4. future, >= 60s
        assert_eq!(relative_time(now + (60).seconds(), now), "in 1 minute");
        assert_eq!(
            relative_time(now + (119).seconds(), now),
            "in 1 minute 59 seconds"
        );
        assert_eq!(relative_time(now + (120).seconds(), now), "in 2 minutes");
        assert_eq!(relative_time(now + (3600).seconds(), now), "in 1 hour");
        assert_eq!(relative_time(now + (7200).seconds(), now), "in 2 hours");
        assert_eq!(relative_time(now + (86400).seconds(), now), "in 1 day");
        assert_eq!(relative_time(now + (172800).seconds(), now), "in 2 days");

        // 5. compound values (human_duration returns up to two units)
        assert_eq!(
            relative_time(now - (3600 + 120).seconds(), now),
            "1 hour 2 minutes ago"
        );
        assert_eq!(
            relative_time(now + (86400 + 7200).seconds(), now),
            "in 1 day 2 hours"
        );
    }

    #[test]
    fn test_is_within_working_hours() {
        use jiff::{civil::Date, tz::TimeZone};
        use std::collections::HashMap;

        let mut working_hours = HashMap::new();
        working_hours.insert(
            "Monday".to_string(),
            WorkingHours {
                start: "09:00".to_string(),
                end: "17:00".to_string(),
            },
        );
        working_hours.insert(
            "Friday".to_string(),
            WorkingHours {
                start: "10:00".to_string(),
                end: "15:00".to_string(),
            },
        );

        let date_mon = Date::new(2026, 6, 15).unwrap();

        let time_10am = Time::new(10, 0, 0, 0).unwrap();
        let dt_mon_10am = time_10am
            .to_datetime(date_mon)
            .to_zoned_datetime(TimeZone::system())
            .unwrap()
            .timestamp();

        let time_8am = Time::new(8, 0, 0, 0).unwrap();
        let dt_mon_8am = time_8am
            .to_datetime(date_mon)
            .to_zoned_datetime(TimeZone::system())
            .unwrap()
            .timestamp();

        let time_6pm = Time::new(18, 0, 0, 0).unwrap();
        let dt_mon_6pm = time_6pm
            .to_datetime(date_mon)
            .to_zoned_datetime(TimeZone::system())
            .unwrap()
            .timestamp();

        assert!(is_within_working_hours(&working_hours, dt_mon_10am));
        assert!(!is_within_working_hours(&working_hours, dt_mon_8am));
        assert!(!is_within_working_hours(&working_hours, dt_mon_6pm));

        let date_tue = Date::new(2026, 6, 16).unwrap();
        let dt_tue_10am = time_10am
            .to_datetime(date_tue)
            .to_zoned_datetime(TimeZone::system())
            .unwrap()
            .timestamp();

        assert!(!is_within_working_hours(&working_hours, dt_tue_10am));

        let date_fri = Date::new(2026, 6, 19).unwrap();
        let dt_fri_10am = time_10am
            .to_datetime(date_fri)
            .to_zoned_datetime(TimeZone::system())
            .unwrap()
            .timestamp();
        let dt_fri_8am = time_8am
            .to_datetime(date_fri)
            .to_zoned_datetime(TimeZone::system())
            .unwrap()
            .timestamp();

        assert!(is_within_working_hours(&working_hours, dt_fri_10am));
        assert!(!is_within_working_hours(&working_hours, dt_fri_8am));
    }

    #[test]
    fn test_parse_rfc3339_utc() {
        use jiff::Timestamp;

        // 1. Valid RFC3339 with 'Z' suffix
        let parsed = parse_rfc3339_utc("2024-01-15T12:00:00Z").unwrap();
        let expected = "2024-01-15T12:00:00Z".parse::<Timestamp>().unwrap();
        assert_eq!(parsed, expected);

        // 2. Valid RFC3339 with positive offset (+03:00)
        let parsed_pos = parse_rfc3339_utc("2024-01-15T15:00:00+03:00").unwrap();
        assert_eq!(parsed_pos, expected);

        // 3. Valid RFC3339 with negative offset (-05:00)
        let parsed_neg = parse_rfc3339_utc("2024-01-15T07:00:00-05:00").unwrap();
        assert_eq!(parsed_neg, expected);

        // 4. Valid RFC3339 with fractional seconds
        let parsed_frac = parse_rfc3339_utc("2024-01-15T12:00:00.123456Z").unwrap();
        assert_eq!(parsed_frac.subsec_nanosecond(), 123_456_000);

        // 5. Invalid string / format errors
        let err1 = parse_rfc3339_utc("not-a-date").unwrap_err();
        assert!(
            err1.to_string()
                .contains("Invalid RFC3339 timestamp 'not-a-date'"),
            "Error string was: {}",
            err1
        );

        let err2 = parse_rfc3339_utc("2024-13-45T12:00:00Z").unwrap_err();
        assert!(
            err2.to_string()
                .contains("Invalid RFC3339 timestamp '2024-13-45T12:00:00Z'"),
            "Error string was: {}",
            err2
        );

        let err3 = parse_rfc3339_utc("2024/01/15 12:00:00").unwrap_err();
        assert!(
            err3.to_string()
                .contains("Invalid RFC3339 timestamp '2024/01/15 12:00:00'"),
            "Error string was: {}",
            err3
        );

        let err4 = parse_rfc3339_utc("").unwrap_err();
        assert!(
            err4.to_string().contains("Invalid RFC3339 timestamp ''"),
            "Error string was: {}",
            err4
        );
    }
}

#[cfg(test)]
mod tests_live_preview {
    use crate::runner::config::{
        ExternalAppSpec, PeriodMode, Repetition, RunnerTask, TaskSchedule,
    };
    use jiff::Timestamp;
    use std::collections::HashMap;

    #[test]
    fn test_live_preview_monthly_full_year_generation() {
        let now = "2024-01-01T00:00:00Z".parse::<Timestamp>().unwrap();
        let task = RunnerTask {
            id: "t1".to_string(),
            name: "Monthly Task".to_string(),
            enabled: true,
            repetition: Repetition::Repeat,
            frequency_seconds: 0,
            next_run_at: String::new(),
            schedules: vec![TaskSchedule::Monthly {
                enabled: true,
                day_of_month: 15,
                at_time: "09:00".to_string(),
                next_run_at: String::new(),
                working_hours: None,
                working_hours_profile_id: None,
            }],
            steps: vec![],
            post_run_steps: vec![],
            last_run_at: String::new(),
            last_status: String::new(),
            timeout_seconds: 3600,
        };

        let app_spec = ExternalAppSpec {
            app_id: "test_app".to_string(),
            args: HashMap::new(),
            period_mode: PeriodMode::Custom,
            start_date: Some("2024-01-01".to_string()),
            end_date: None,
            start_date_arg: None,
            end_date_arg: None,
        };

        let occs = crate::runner::config::schedule::generate_upcoming_executions_for_app(
            &task, &app_spec, now, 10,
        )
        .unwrap();
        assert_eq!(
            occs.len(),
            10,
            "Should generate exactly 10 upcoming executions when end_date is unbounded"
        );
    }
}

#[cfg(test)]
mod tests_due_now {
    use super::*;
    use jiff::Timestamp;

    #[test]
    fn test_scheduled_execution_due_now() {
        let schedule = TaskSchedule::Interval {
            enabled: true,
            every_seconds: 60,
            working_hours: None,
            working_hours_profile_id: None,
            start_time: None,
            next_run_at: String::new(),
        };

        let now = "2024-01-01T12:00:00Z".parse::<Timestamp>().unwrap();
        // If next_run_at is empty, it's due immediately.
        assert!(schedule.due_now(now));

        // If next_run_at is in the past, it's due.
        let past = "2024-01-01T11:59:00Z".parse::<Timestamp>().unwrap();
        let schedule_past = TaskSchedule::Interval {
            enabled: true,
            every_seconds: 60,
            working_hours: None,
            working_hours_profile_id: None,
            start_time: None,
            next_run_at: past.to_string(),
        };
        assert!(schedule_past.due_now(now));

        // If next_run_at is in the future, it's NOT due.
        let future = "2024-01-01T12:01:00Z".parse::<Timestamp>().unwrap();
        let schedule_future = TaskSchedule::Interval {
            enabled: true,
            every_seconds: 60,
            working_hours: None,
            working_hours_profile_id: None,
            start_time: None,
            next_run_at: future.to_string(),
        };
        assert!(!schedule_future.due_now(now));
    }

    #[test]
    fn open_ended_custom_preview_keeps_generating_after_initial_period_end() {
        let now = Timestamp::now();
        let start_date = jiff::ZonedDateTime::now()
            .date()
            .checked_sub(1.day())
            .unwrap()
            .strftime("%Y-%m-%d")
            .to_string();

        let task = RunnerTask {
            id: "preview-test".to_string(),
            name: "Preview test".to_string(),
            enabled: true,
            repetition: Repetition::Once,
            frequency_seconds: 0,
            next_run_at: String::new(),
            schedules: vec![TaskSchedule::Interval {
                enabled: true,
                every_seconds: 3_600,
                working_hours: None,
                working_hours_profile_id: None,
                start_time: None,
                next_run_at: String::new(),
            }],
            steps: Vec::new(),
            post_run_steps: Vec::new(),
            last_run_at: String::new(),
            last_status: String::new(),
            timeout_seconds: 0,
        };
        let app_spec = ExternalAppSpec {
            app_id: "preview-test".to_string(),
            args: std::collections::HashMap::new(),
            period_mode: PeriodMode::Custom,
            start_date: Some(start_date),
            end_date: None,
            start_date_arg: None,
            end_date_arg: None,
        };

        let upcoming = generate_upcoming_executions_for_app(&task, &app_spec, now, 10).unwrap();

        assert!(
            !upcoming.is_empty(),
            "an open-ended Custom preview must not stop at the initial day's end"
        );
        assert!(upcoming.iter().all(|item| item.scheduled_at >= now));
    }
}
