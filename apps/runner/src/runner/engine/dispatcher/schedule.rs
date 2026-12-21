use crate::runner::config::{
    next_daily_run_after, next_monthly_run_after, next_weekly_run_after, parse_rfc3339_utc,
    Repetition, RunnerConfig, RunnerTask, TaskSchedule,
};
use crate::runner::engine::state::ExecutionPolicy;
use jiff::{civil::Time, tz::TimeZone, Timestamp, ToSpan};

pub fn policy_from_config(cfg: &RunnerConfig) -> ExecutionPolicy {
    ExecutionPolicy {
        allow_shell_tasks: cfg.allow_shell_tasks,
        shell_timeout_seconds: cfg.shell_timeout_seconds,
        post_run_timeout_seconds: cfg.post_run_timeout_seconds,
        min_task_interval_seconds: cfg.min_task_interval_seconds.max(1),
        registered_apps: cfg.registered_apps.clone(),
        log_retention_days: cfg.log_retention_days,
    }
}

pub fn set_schedule_enabled(schedule: &mut TaskSchedule, enabled_value: bool) {
    match schedule {
        TaskSchedule::Once { enabled, .. }
        | TaskSchedule::Interval { enabled, .. }
        | TaskSchedule::DailyTimes { enabled, .. }
        | TaskSchedule::Weekly { enabled, .. }
        | TaskSchedule::Monthly { enabled, .. } => *enabled = enabled_value,
    }
}

pub fn advance_schedule(
    schedule: &mut TaskSchedule,
    now: Timestamp,
    min_task_interval_seconds: u64,
) {
    match schedule {
        TaskSchedule::Once {
            enabled,
            next_run_at,
        } => {
            *enabled = false;
            next_run_at.clear();
        }
        TaskSchedule::Interval {
            every_seconds,
            next_run_at,
            start_time,
            working_hours,
            ..
        } => {
            let effective_frequency = (*every_seconds).max(min_task_interval_seconds.max(1));
            let interval = effective_frequency as i64;
            let next = if let Some(start) = start_time
                .as_deref()
                .filter(|value| !value.trim().is_empty())
            {
                if let Ok(start_time) = Time::strptime("%H:%M", start.trim()) {
                    let local_now = now.to_zoned_datetime(TimeZone::system());
                    match start_time
                        .to_datetime(local_now.date())
                        .to_zoned_datetime(TimeZone::system())
                    {
                        Ok(start_at) => {
                            let start_at = start_at.timestamp();
                            if start_at > now {
                                start_at
                            } else {
                                let elapsed = now.as_second().saturating_sub(start_at.as_second());
                                let remainder = elapsed % interval;
                                now + if remainder == 0 {
                                    interval.seconds()
                                } else {
                                    (interval - remainder).seconds()
                                }
                            }
                        }
                        Err(_) => now + interval.seconds(),
                    }
                } else {
                    now + interval.seconds()
                }
            } else {
                now + interval.seconds()
            };
            let next = working_hours.as_ref().map_or(next, |hours| {
                crate::runner::config::next_working_time(hours, next)
            });
            *every_seconds = effective_frequency;
            *next_run_at = next.to_string();
        }
        TaskSchedule::DailyTimes {
            times,
            next_run_at,
            working_hours,
            ..
        } => match next_daily_run_after(times, now, working_hours.as_ref()) {
            Ok(next) => *next_run_at = next,
            Err(error) => *next_run_at = format!("invalid: {}", error),
        },
        TaskSchedule::Weekly {
            next_run_at,
            day_of_week,
            at_time,
            working_hours,
            ..
        } => match next_weekly_run_after(day_of_week, at_time, now, working_hours.as_ref()) {
            Ok(next) => *next_run_at = next,
            Err(error) => *next_run_at = format!("invalid: {}", error),
        },
        TaskSchedule::Monthly {
            next_run_at,
            day_of_month,
            at_time,
            working_hours,
            ..
        } => match next_monthly_run_after(*day_of_month, at_time, now, working_hours.as_ref()) {
            Ok(next) => *next_run_at = next,
            Err(error) => *next_run_at = format!("invalid: {}", error),
        },
    }
}

pub fn schedule_is_due(schedule: &TaskSchedule, now: Timestamp) -> bool {
    if !schedule.enabled() {
        return false;
    }

    match schedule {
        TaskSchedule::Once { next_run_at, .. } => {
            if next_run_at.is_empty() {
                // Run immediately
                true
            } else {
                match parse_rfc3339_utc(next_run_at) {
                    Ok(scheduled_time) => now >= scheduled_time,
                    Err(_) => false,
                }
            }
        }
        TaskSchedule::Interval {
            next_run_at,
            working_hours,
            start_time,
            ..
        } => {
            let is_due = if next_run_at.is_empty() {
                true
            } else {
                match parse_rfc3339_utc(next_run_at) {
                    Ok(next_time) => now >= next_time,
                    Err(_) => false,
                }
            };

            if is_due {
                if let Some(wh) = working_hours {
                    if !crate::runner::config::is_within_working_hours(wh, now) {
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
        TaskSchedule::DailyTimes {
            next_run_at,
            working_hours,
            ..
        } => {
            let is_due = if next_run_at.is_empty() {
                false
            } else {
                match parse_rfc3339_utc(next_run_at) {
                    Ok(next_time) => now >= next_time,
                    Err(_) => false,
                }
            };

            if is_due {
                if let Some(wh) = working_hours {
                    crate::runner::config::is_working_day(wh, now)
                } else {
                    true
                }
            } else {
                false
            }
        }
        TaskSchedule::Weekly { next_run_at, .. } => {
            if next_run_at.is_empty() {
                false
            } else {
                match parse_rfc3339_utc(next_run_at) {
                    Ok(next_time) => now >= next_time,
                    Err(_) => false,
                }
            }
        }
        TaskSchedule::Monthly { next_run_at, .. } => {
            if next_run_at.is_empty() {
                false
            } else {
                match parse_rfc3339_utc(next_run_at) {
                    Ok(next_time) => now >= next_time,
                    Err(_) => false,
                }
            }
        }
    }
}

pub fn update_next_run(task: &mut RunnerTask, now: Timestamp, min_task_interval_seconds: u64) {
    task.last_run_at = now.to_string();
    if !task.schedules.is_empty() {
        for schedule in &mut task.schedules {
            if schedule.due_now(now) {
                advance_schedule(schedule, now, min_task_interval_seconds);
            }
        }
        return;
    }

    match task.repetition {
        Repetition::Once => {
            task.enabled = false;
            task.next_run_at = String::new();
        }
        Repetition::Repeat => {
            let effective_frequency = task.frequency_seconds.max(min_task_interval_seconds.max(1));
            let next = now + (effective_frequency as i64).seconds();
            task.next_run_at = next.to_string();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::runner::config::{next_daily_run_after, Repetition};

    #[test]
    fn legacy_repeat_task_is_not_due_without_next_run() {
        let task = RunnerTask {
            id: "legacy".to_string(),
            name: "Legacy".to_string(),
            enabled: true,
            repetition: Repetition::Repeat,
            frequency_seconds: 60,
            next_run_at: String::new(),
            schedules: Vec::new(),
            steps: Vec::new(),
            post_run_steps: Vec::new(),
            last_run_at: String::new(),
            last_status: String::new(),
            timeout_seconds: 0,
        };

        // Manual tasks (no schedule or next_run_at) should not be due automatically.
        assert!(!task.due_now(Timestamp::now()));
    }

    #[test]
    fn daily_local_schedule_gets_future_next_run() {
        let now = Timestamp::now();
        let next =
            next_daily_run_after(&["00:00".to_string(), "23:59".to_string()], now, None).unwrap();
        let next = parse_rfc3339_utc(&next).unwrap();
        assert!(next > now);
    }
}
