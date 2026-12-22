#![allow(unused_imports)]
use super::components::*;
use super::forms::*;
use super::helpers::*;
use super::icons::*;
use super::HttpRequest;
use super::TAILWIND_CDN;
use crate::runner::config::*;
use crate::runner::engine::*;
use anyhow::{Context, Result};
use jiff::{tz::TimeZone, Timestamp};
use std::collections::HashMap;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tracing::{error, info};
pub(crate) fn render_dashboard(
    cfg: &RunnerConfig,
    status: &crate::runner::engine::RunnerStatus,
    _toast: Option<&str>,
) -> String {
    let mut rows = String::new();
    if cfg.tasks.is_empty() {
        rows = "<tr><td colspan='5' class='px-6 py-12 text-center text-gray-500'>No tasks configured.</td></tr>".to_string();
    } else {
        for task in &cfg.tasks {
            rows.push_str(&render_task_row(task, status));
        }
    }

    let header = page_header(
        "Dashboard",
        "Schedule CRM work and shell command groups from one local control panel.",
        &format!(
            "{} {} {} {}",
            secondary_button("Apps", Some("/apps"), Some(&icon_cube("w-4 h-4 mr-2"))),
            run_all_now_button(),
            secondary_button("Task Groups", Some("/groups"), None),
            primary_button(
                "New Task",
                Some("/new-task"),
                Some(&icon_plus("w-4 h-4 mr-2"))
            )
        ),
    );

    let stats_grid = format!(
        "<div class='grid grid-cols-1 md:grid-cols-2 lg:grid-cols-4 gap-4 mb-8'>{}</div>",
        render_status_cards(status)
    );

    let table_html = format!(
        "<div class='overflow-x-auto'>
            <table class='min-w-full divide-y divide-gray-200 text-sm'>
                <thead class='bg-gray-50'><tr>
                    <th scope='col' class='px-6 py-3 text-left font-semibold text-gray-900'>Task Name / ID</th>
                    <th scope='col' class='px-6 py-3 text-left font-semibold text-gray-900'>Status</th>
                    <th scope='col' class='px-6 py-3 text-left font-semibold text-gray-900'>Schedule</th>
                    <th scope='col' class='px-6 py-3 text-left font-semibold text-gray-900'>Actions</th>
                    <th scope='col' class='px-6 py-3 text-left font-semibold text-gray-900'>Controls</th>
                </tr></thead>
                <tbody class='bg-white divide-y divide-gray-200'>{}</tbody>
            </table>
        </div>",
        rows
    );

    let card_html = card("Configured Tasks", &table_html, None);
    let status_json = serde_json::to_string(status)
        .unwrap_or_else(|_| "{}".to_string())
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026");
    let status_watcher = format!(
        "<div class='hidden' x-data='dashboardStatus()' x-init='init($el.dataset.initialStatus)' data-initial-status='{}'></div>",
        escape_html(&status_json)
    );

    layout(
        "Dashboard",
        &format!("{}{}{}{}", header, stats_grid, card_html, status_watcher),
    )
}

fn run_all_now_button() -> String {
    format!(
        r#"<form method='POST' action='/run-all' class='inline'>
            <button type='submit' class='inline-flex items-center px-4 py-2 border border-gray-300 text-sm font-medium rounded-md text-gray-700 bg-white hover:bg-gray-50 focus:outline-none focus:ring-2 focus:ring-offset-2 focus:ring-emerald-500 shadow-sm'>
                {}Run All Now
            </button>
        </form>"#,
        icon_play("w-4 h-4 mr-2")
    )
}

pub(crate) fn render_task_groups_page(cfg: &RunnerConfig) -> String {
    let mut rows = String::new();
    if cfg.task_groups.is_empty() {
        rows.push_str("<tr><td colspan='4' class='px-6 py-8 text-center text-gray-500'>No saved task groups yet.</td></tr>");
    } else {
        for group in &cfg.task_groups {
            let matched = cfg.tasks.iter().filter(|task| group.matches(task)).count();
            let filters = group
                .filters
                .iter()
                .map(|filter| match filter {
                    TaskFilter::NameContains { value } => {
                        format!("Name contains “{}”", escape_html(value))
                    }
                    TaskFilter::Enabled { value: true } => "Enabled".to_string(),
                    TaskFilter::Enabled { value: false } => "Disabled".to_string(),
                    TaskFilter::LastFailed => "Last Failed".to_string(),
                })
                .collect::<Vec<_>>()
                .join(" OR ");
            let explicit = if group.task_ids.is_empty() {
                String::new()
            } else {
                format!("{} selected task ID(s)", group.task_ids.len())
            };
            let description = [explicit, filters]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" OR ");
            rows.push_str(&format!(
                "<tr>
                    <td class='px-4 py-3'><div class='font-medium text-gray-900'>{}</div><div class='text-xs text-gray-500'>{}</div></td>
                    <td class='px-4 py-3 text-sm text-gray-700'>{}</td>
                    <td class='px-4 py-3 text-sm font-semibold text-gray-900'>{}</td>
                    <td class='px-4 py-3 whitespace-nowrap text-sm'>
                        <a class='text-blue-600 hover:text-blue-800 mr-3' href='/groups/preview/{}'>Preview</a>
                        <form class='inline' method='POST' action='/groups/run/{}'><button class='text-emerald-600 hover:text-emerald-800 mr-3' type='submit'>Run</button></form>
                        <form class='inline' method='POST' action='/groups/delete/{}' @submit.prevent='if (window.confirm(`Delete this group?`)) $el.submit()'><button class='text-red-600 hover:text-red-800' type='submit'>Delete</button></form>
                    </td>
                </tr>",
                escape_html(&group.name), escape_html(&group.id),
                if description.is_empty() { "No conditions".to_string() } else { description },
                matched,
                escape_html(&group.id), escape_html(&group.id), escape_html(&group.id)
            ));
        }
    }

    let body = format!(
        "<div class='space-y-8'>
            <div class='flex items-center justify-between'>
                <div><h1 class='text-xl font-semibold text-gray-900'>Task Groups & Filters</h1><p class='mt-1 text-sm text-gray-600'>Save reusable task selections. Explicit task IDs and filter conditions are combined with OR.</p></div>
                <a href='/' class='text-sm text-gray-600 hover:text-gray-900'>Back to Dashboard</a>
            </div>
            <div class='bg-white shadow rounded-lg p-6'>
                <h2 class='font-semibold text-gray-900 mb-4'>Create Task Group</h2>
                <form method='POST' action='/groups/create' class='space-y-4'>
                    <div><label class='block text-sm font-medium text-gray-700 mb-1'>Group name</label><input name='name' required maxlength='100' class='w-full border border-gray-300 rounded-md p-2' placeholder='e.g. Failed CRM reports'></div>
                    <div><label class='block text-sm font-medium text-gray-700 mb-1'>Select specific tasks (optional)</label><input name='task_ids' class='w-full border border-gray-300 rounded-md p-2' placeholder='Optional: task_id_1, task_id_2'><p class='text-xs text-gray-500 mt-1'>Enter comma-separated task IDs. These are included in addition to matching filters.</p></div>
                    <div class='grid grid-cols-1 md:grid-cols-3 gap-4'>
                        <div><label class='block text-sm font-medium text-gray-700 mb-1'>Name contains</label><input name='name_contains' class='w-full border border-gray-300 rounded-md p-2' placeholder='Optional text'></div>
                        <div><label class='block text-sm font-medium text-gray-700 mb-1'>Enabled state</label><select name='enabled_filter' class='w-full border border-gray-300 rounded-md p-2'><option value='any'>Any</option><option value='enabled'>Enabled</option><option value='disabled'>Disabled</option></select></div>
                        <label class='flex items-center gap-2 text-sm text-gray-700 mt-6'><input type='checkbox' name='last_failed' value='on'> Last Failed</label>
                    </div>
                    <p class='text-xs text-gray-500'>All selected conditions use OR: a task is included when it matches any selected condition.</p>
                    <button type='submit' class='inline-flex items-center px-4 py-2 rounded-md bg-emerald-600 text-white text-sm font-medium hover:bg-emerald-700'>Save Group</button>
                </form>
            </div>
            <div class='bg-white shadow rounded-lg overflow-hidden'>
                <div class='px-6 py-4 border-b'><h2 class='font-semibold text-gray-900'>Saved Groups</h2></div>
                <div class='overflow-x-auto'><table class='min-w-full divide-y divide-gray-200'><thead class='bg-gray-50'><tr><th class='px-4 py-3 text-left text-xs uppercase text-gray-500'>Group</th><th class='px-4 py-3 text-left text-xs uppercase text-gray-500'>Matching rules</th><th class='px-4 py-3 text-left text-xs uppercase text-gray-500'>Preview count</th><th class='px-4 py-3 text-left text-xs uppercase text-gray-500'>Actions</th></tr></thead><tbody class='divide-y divide-gray-200'>{}</tbody></table></div>
            </div>
        </div>",
        rows
    );
    layout("Task Groups", &body)
}

pub(crate) fn render_task_group_preview(cfg: &RunnerConfig, group: &TaskGroup) -> String {
    let mut rows = String::new();
    let matched: Vec<_> = cfg
        .tasks
        .iter()
        .filter(|task| group.matches(task))
        .collect();
    if matched.is_empty() {
        rows.push_str("<tr><td colspan='4' class='px-4 py-8 text-center text-gray-500'>No tasks match this group.</td></tr>");
    } else {
        for task in &matched {
            rows.push_str(&format!(
                "<tr><td class='px-4 py-3 font-medium'>{}</td><td class='px-4 py-3 font-mono text-xs'>{}</td><td class='px-4 py-3'>{}</td><td class='px-4 py-3'>{}</td></tr>",
                escape_html(&task.name), escape_html(&task.id),
                if task.enabled { "Enabled" } else { "Disabled" },
                escape_html(&task.last_status)
            ));
        }
    }
    let body = format!(
        "<div class='space-y-6'>
            <div class='flex items-center justify-between'><div><h1 class='text-xl font-semibold text-gray-900'>Preview: {}</h1><p class='text-sm text-gray-600 mt-1'>{} matching task(s). Conditions use OR.</p></div><a href='/groups' class='text-sm text-gray-600'>Back to Groups</a></div>
            <div class='bg-white shadow rounded-lg overflow-hidden'><div class='overflow-x-auto'><table class='min-w-full divide-y divide-gray-200'><thead class='bg-gray-50'><tr><th class='px-4 py-3 text-left'>Task</th><th class='px-4 py-3 text-left'>ID</th><th class='px-4 py-3 text-left'>Enabled</th><th class='px-4 py-3 text-left'>Last Status</th></tr></thead><tbody class='divide-y divide-gray-200'>{}</tbody></table></div></div>
            <div class='flex gap-3'><form method='POST' action='/groups/run/{}'><button type='submit' class='px-4 py-2 rounded-md bg-emerald-600 text-white text-sm font-medium' {}>Run Matching Tasks</button></form><a href='/groups' class='px-4 py-2 rounded-md border text-sm'>Cancel</a></div>
        </div>",
        escape_html(&group.name), matched.len(), rows, escape_html(&group.id),
        if matched.is_empty() { "disabled" } else { "" }
    );
    layout("Task Group Preview", &body)
}

pub(crate) fn render_status_cards(status: &crate::runner::engine::RunnerStatus) -> String {
    format!(
        "{}{}{}{}",
        stat_card(
            "Running Tasks",
            &status.running_tasks_count.to_string(),
            "Currently executing"
        ),
        stat_card(
            "Queued Tasks",
            &status.queued_tasks_count.to_string(),
            "Waiting in queue"
        ),
        stat_card(
            "Last Task Executed",
            if status.last_task_id.is_empty() {
                "None"
            } else {
                &status.last_task_id
            },
            "Recent activity"
        ),
        stat_card(
            "Last Error",
            if status.last_error.is_empty() {
                "None"
            } else {
                &status.last_error
            },
            "System health"
        )
    )
}

pub(crate) fn render_task_row(
    task: &RunnerTask,
    status: &crate::runner::engine::RunnerStatus,
) -> String {
    let active_badge = if task.enabled {
        status_badge(true, "Active", "Inactive")
    } else {
        status_badge(false, "Active", "Inactive")
    };

    let exec_status_badge = if let Some(app_id) = status.waiting_for_app.get(&task.id) {
        badge(
            &format!("Waiting for {}", app_id),
            "bg-yellow-100 text-yellow-800",
        )
    } else if status.running_task_ids.contains(&task.id) {
        badge("Running", "bg-blue-100 text-blue-800")
    } else if status.queued_task_ids.contains(&task.id) {
        badge("Waiting", "bg-yellow-100 text-yellow-800")
    } else if task.last_status.to_lowercase().contains("ok")
        || task.last_status.to_lowercase().contains("success")
    {
        badge("Success", "bg-green-100 text-green-800")
    } else if task.last_status.to_lowercase().contains("error")
        || task.last_status.to_lowercase().contains("fail")
    {
        badge("Error", "bg-red-100 text-red-800")
    } else {
        badge("Ready", "bg-gray-100 text-gray-800")
    };

    let task_status = format!(
        "{}<div class='mt-1'>{}</div>",
        active_badge, exec_status_badge
    );

    let schedules_text = task
        .schedules
        .iter()
        .map(|s| {
            let next = match s {
                TaskSchedule::Interval { next_run_at, .. } => next_run_at,
                TaskSchedule::DailyTimes { next_run_at, .. } => next_run_at,
                TaskSchedule::Weekly { next_run_at, .. } => next_run_at,
                TaskSchedule::Monthly { next_run_at, .. } => next_run_at,
                TaskSchedule::Once { next_run_at, .. } => next_run_at,
            };
            let mut base = human_schedule(s);
            if !next.is_empty() {
                base.push_str(" <br><span class='text-xs text-gray-500'>Next: ");
                base.push_str(&human_datetime(next));
                base.push_str("</span>");
            }
            base
        })
        .fold(String::new(), |mut acc, s| {
            if !acc.is_empty() {
                acc.push_str("<div class=\'mt-2\'></div>");
            }
            acc.push_str(&s);
            acc
        });

    let schedule_display = if schedules_text.is_empty() {
        "<span class='text-gray-400 italic text-xs'>Manual</span>".to_string()
    } else {
        schedules_text
    };

    format!(
        "<tr>
            <td class='px-6 py-4 align-top'>
                <div class='font-medium text-gray-900'>{}</div>
                <div class='text-xs font-mono text-gray-500 mt-1'>{}</div>
            </td>
            <td class='px-6 py-4 align-top whitespace-nowrap'>{}</td>
            <td class='px-6 py-4 align-top'>{}</td>
            <td class='px-6 py-4 align-top whitespace-nowrap text-sm font-medium'>
                <a href='/edit/{}' class='text-emerald-600 hover:text-emerald-900 mr-4 inline-flex items-center'>{} Edit</a>
                <form action='/delete/{}' method='POST' class='inline' @submit.prevent='if (window.confirm(`Delete task?`)) $el.submit()'><button type='submit' class='text-red-600 hover:text-red-900 inline-flex items-center font-medium'>{} Delete</button></form>
            </td>
            <td class='px-6 py-4 align-top whitespace-nowrap space-x-2'>
                <form action='/run/{}' method='POST' class='inline-block'>
                    <button type='submit' class='inline-flex items-center px-2.5 py-1.5 border border-gray-300 shadow-sm text-xs font-medium rounded text-gray-700 bg-white hover:bg-gray-50 focus:outline-none'>
                        {} Run Now
                    </button>
                </form>
                <form action='/{}' method='POST' class='inline-block'>
                    <input type='hidden' name='enabled' value='{}'>
                    <button type='submit' class='inline-flex items-center px-2.5 py-1.5 border border-gray-300 shadow-sm text-xs font-medium rounded text-gray-700 bg-white hover:bg-gray-50 focus:outline-none'>
                        {}
                    </button>
                </form>
            </td>
        </tr>",
        escape_html(&task.name),
        escape_html(&task.id),
        task_status,
        schedule_display,
        escape_html(&task.id),
        icon_edit("w-4 h-4 mr-1"),
        escape_html(&task.id),
        icon_trash("w-4 h-4 mr-1"),
        escape_html(&task.id),
        icon_play("w-4 h-4 mr-1"),
        if task.enabled { format!("disable/{}", escape_html(&task.id)) } else { format!("enable/{}", escape_html(&task.id)) },
        if task.enabled { "false" } else { "true" },
        if task.enabled { "Disable" } else { "Enable" },
    )
}

pub(crate) fn render_task_form(
    profiles: &[crate::runner::config::WorkingHoursProfile],
    title: &str,
    action: &str,
    submit_label: &str,
    task: Option<&RunnerTask>,
    error: Option<&str>,
) -> String {
    let id = task.map(|t| t.id.as_str()).unwrap_or_default();
    let name = task.map(|t| t.name.as_str()).unwrap_or_default();
    let enabled = task.map(|t| t.enabled).unwrap_or(true);

    let timeout_seconds = task.map(|t| t.timeout_seconds).unwrap_or(0);
    let timeout_seconds_str = if timeout_seconds > 0 {
        timeout_seconds.to_string()
    } else {
        String::new()
    };

    let steps_json = task
        .map(|t| serde_json::to_string(&t.steps).unwrap_or_else(|_| "[]".to_string()))
        .unwrap_or_else(|| "[]".to_string());
    let post_run_steps_json = task
        .map(|t| serde_json::to_string(&t.post_run_steps).unwrap_or_else(|_| "[]".to_string()))
        .unwrap_or_else(|| "[]".to_string());

    let error_html = error
        .map(|message| {
            format!(
                "<div class='rounded border border-red-200 bg-red-50 px-4 py-3 text-red-800 text-sm'>{}</div>",
                escape_html(message)
            )
        })
        .unwrap_or_default();

    let form_html = format!(
        "<div class='max-w-4xl mx-auto space-y-5'>\
            <div><a class='text-sm font-semibold text-emerald-700' href='/'>Back to dashboard</a><h1 class='text-3xl font-bold text-gray-900 mt-3'>{title}</h1></div>\
            {error_html}\
            <form class='bg-white border border-gray-200 rounded shadow-sm p-5 space-y-5' method='post' action='{action}' @input='window.schedulePreviewUpdate()' @change='window.schedulePreviewUpdate()' @submit.prevent='if (window.runnerFormSubmit($event)) $el.submit()'>\
                <div class='grid md:grid-cols-2 gap-4'>\
                    {id_field}\
                    {name_field}\
                </div>\
                <div class='mb-2'>\
                    <label class='flex items-center gap-2 text-sm font-semibold text-gray-800 h-full mt-4'><input type='checkbox' name='enabled' value='on' {checked_attr}> Task Enabled</label>\
                </div>\
                <div class='grid md:grid-cols-2 gap-4'>\
                    <label class='block mb-4'>\
                        <span class='text-sm font-semibold text-gray-700'>Timeout (Seconds)</span>\
                        <input class='mt-1 block w-full rounded border border-gray-300 px-3 py-2 text-sm' type='number' name='timeout_seconds' value='{timeout_val}' placeholder='0 (Global default)'>\
                        <p class='text-xs text-gray-500 mt-1'>Overrides the global timeout.</p>\
                    </label>\
                </div>\
{schedule_editor}\
                <div class='mb-4'>\
                    <div class='flex items-center justify-between mb-2'>\
                        <h3 class='text-lg font-semibold text-gray-800'>Steps</h3>\
                        <button type='button' id='add-step-btn' @click='window.addRunnerStep(`steps-container`, false)' class='rounded border border-gray-300 bg-emerald-600 text-white px-3 py-1 text-sm font-semibold hover:bg-emerald-700'>+ Add step</button>\
                    </div>\
                    <div id='steps-container' class='space-y-4'></div>\
                    <input type='hidden' id='steps-hidden' name='steps' value='{steps_val}'>\
                </div>\
                <div class='mb-4 p-4 border border-gray-200 bg-gray-50 rounded'>\
                    <div class='flex items-center justify-between mb-2'>\
                        <h3 class='text-lg font-semibold text-gray-800'>Post Run Steps</h3>\
                        <button type='button' id='add-post-run-step-btn' @click='window.addRunnerStep(`post-run-steps-container`, true)' class='rounded border border-gray-300 bg-emerald-600 text-white px-3 py-1 text-sm font-semibold hover:bg-emerald-700'>+ Add post run step</button>\
                    </div>\
                    <p class='text-xs text-gray-500 mb-4'>These steps execute only if the main pipeline succeeds.</p>\
                    <div id='post-run-steps-container' class='space-y-4'></div>\
                    <input type='hidden' id='post-run-steps-hidden' name='post_run_steps' value='{post_run_steps_val}'>\
                </div>\
                <div class='pt-4 border-t border-gray-200 flex justify-end space-x-3'>\
                    <a href='/' class='inline-flex justify-center rounded-md border border-gray-300 bg-white px-4 py-2 text-sm font-medium text-gray-700 shadow-sm hover:bg-gray-50 focus:outline-none focus:ring-2 focus:ring-emerald-500 focus:ring-offset-2'>Cancel</a>\
                    <button type='submit' class='inline-flex justify-center rounded-md border border-transparent bg-emerald-600 px-4 py-2 text-sm font-medium text-white shadow-sm hover:bg-emerald-700 focus:outline-none focus:ring-2 focus:ring-emerald-500 focus:ring-offset-2'>{submit_label}</button>\
                </div>\
            </form>\
        </div>",
        title = escape_html(title),
        error_html = error_html,
        action = action,
        id_field = input_field("ID", "id", id),
        name_field = input_field("Name", "name", name),
        checked_attr = if enabled { "checked" } else { "" },
        timeout_val = escape_html(&timeout_seconds_str),
        schedule_editor = schedule_editor_html(task, profiles),
        steps_val = escape_html(&steps_json),
        post_run_steps_val = escape_html(&post_run_steps_json),
        submit_label = escape_html(submit_label)
    );
    layout(title, &form_html)
}

pub(crate) fn schedule_editor_html(
    task: Option<&RunnerTask>,
    profiles: &[crate::runner::config::WorkingHoursProfile],
) -> String {
    let rows = if let Some(task) = task {
        schedule_rows_html(task, profiles)
    } else {
        String::new()
    };
    let profiles_json = serde_json::to_string(profiles).unwrap_or_else(|_| "[]".to_string());

    format!(
        "<div class='space-y-3'>\
            <div class='flex items-center justify-between'>\
                <span class='text-sm font-semibold text-gray-800'>Schedules</span>\
                <button type='button' id='add-schedule-row' @click='window.addRunnerScheduleRow()' class='rounded border border-gray-300 bg-emerald-600 text-white px-3 py-1 text-sm font-semibold hover:bg-emerald-700'>+ Add schedule</button>\
            </div>\
            <div id='schedule-rows' class='space-y-3' data-profiles='{}' @click='window.handleRunnerScheduleClick($event)' @change='window.handleRunnerScheduleChange($event)'>{}</div>\
            <input type='hidden' id='schedules-hidden' name='schedules' value=''>\
            <p class='text-xs text-gray-500'>Select one or more schedules. Supports: Interval, Once, Daily at specific times, Weekly on day, or Monthly on day.</p>\
        </div>",
        escape_html(&profiles_json),
        rows
    )
}

pub(crate) fn schedule_rows_html(
    task: &RunnerTask,
    profiles: &[crate::runner::config::WorkingHoursProfile],
) -> String {
    let mut rows = Vec::new();
    let mut index = 0;
    for schedule in &task.schedules {
        match schedule {
            TaskSchedule::Interval {
                every_seconds,
                working_hours,
                working_hours_profile_id,
                ..
            } => {
                rows.push(schedule_row_html(
                    index,
                    "interval",
                    &compact_duration(*every_seconds),
                    "",
                    "",
                    "",
                    "",
                    working_hours.as_ref(),
                    working_hours_profile_id.as_deref(),
                    Some(task),
                    profiles,
                ));
                index += 1;
            }
            TaskSchedule::Once { next_run_at, .. } => {
                rows.push(schedule_row_html(
                    index,
                    "once",
                    "1h",
                    &local_datetime_value(next_run_at),
                    "",
                    "",
                    "",
                    None,
                    None,
                    Some(task),
                    profiles,
                ));
                index += 1;
            }
            TaskSchedule::DailyTimes {
                times,
                working_hours,
                working_hours_profile_id,
                ..
            } => {
                rows.push(schedule_row_html(
                    index,
                    "daily",
                    "1h",
                    "",
                    &times.join(", "),
                    "",
                    "",
                    working_hours.as_ref(),
                    working_hours_profile_id.as_deref(),
                    Some(task),
                    profiles,
                ));
                index += 1;
            }
            TaskSchedule::Weekly {
                day_of_week,
                working_hours,
                working_hours_profile_id,
                ..
            } => {
                rows.push(schedule_row_html(
                    index,
                    "weekly",
                    "1h",
                    "",
                    "",
                    day_of_week,
                    "",
                    working_hours.as_ref(),
                    working_hours_profile_id.as_deref(),
                    Some(task),
                    profiles,
                ));
                index += 1;
            }
            TaskSchedule::Monthly {
                day_of_month,
                working_hours,
                working_hours_profile_id,
                ..
            } => {
                rows.push(schedule_row_html(
                    index,
                    "monthly",
                    "1h",
                    "",
                    "",
                    "",
                    &day_of_month.to_string(),
                    working_hours.as_ref(),
                    working_hours_profile_id.as_deref(),
                    Some(task),
                    profiles,
                ));
                index += 1;
            }
        }
    }
    rows.join("")
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn schedule_row_html(
    index: usize,
    kind: &str,
    interval_value: &str,
    once_value: &str,
    daily_value: &str,
    weekly_value: &str,
    monthly_value: &str,
    working_hours: Option<&std::collections::HashMap<String, crate::runner::config::WorkingHours>>,
    working_hours_profile_id: Option<&str>,
    task: Option<&RunnerTask>,
    profiles: &[crate::runner::config::WorkingHoursProfile],
) -> String {
    let interval_hidden = if kind == "interval" { "" } else { "hidden" };
    let once_hidden = if kind == "once" { "" } else { "hidden" };
    let daily_hidden = if kind == "daily" { "" } else { "hidden" };
    let weekly_hidden = if kind == "weekly" { "" } else { "hidden" };
    let monthly_hidden = if kind == "monthly" { "" } else { "hidden" };

    let is_wh_hidden = if kind == "interval" || kind == "daily" {
        ""
    } else {
        "hidden"
    };
    let is_st_hidden = if kind == "interval" || kind == "weekly" || kind == "monthly" {
        ""
    } else {
        "hidden"
    };

    let mut start_time_val = String::new();
    if let Some(schedules) = task.map(|t| &t.schedules) {
        for s in schedules {
            match s {
                TaskSchedule::Interval {
                    start_time: Some(st),
                    ..
                } => start_time_val = st.clone(),
                TaskSchedule::Weekly { at_time, .. } => start_time_val = at_time.clone(),
                TaskSchedule::Monthly { at_time, .. } => start_time_val = at_time.clone(),
                _ => {}
            }
        }
    }

    let wh_mon = working_hours
        .and_then(|wh| wh.get("Monday"))
        .map(|h| format!("{}-{}", h.start, h.end))
        .unwrap_or_default();
    let wh_tue = working_hours
        .and_then(|wh| wh.get("Tuesday"))
        .map(|h| format!("{}-{}", h.start, h.end))
        .unwrap_or_default();
    let wh_wed = working_hours
        .and_then(|wh| wh.get("Wednesday"))
        .map(|h| format!("{}-{}", h.start, h.end))
        .unwrap_or_default();
    let wh_thu = working_hours
        .and_then(|wh| wh.get("Thursday"))
        .map(|h| format!("{}-{}", h.start, h.end))
        .unwrap_or_default();
    let wh_fri = working_hours
        .and_then(|wh| wh.get("Friday"))
        .map(|h| format!("{}-{}", h.start, h.end))
        .unwrap_or_default();
    let wh_sat = working_hours
        .and_then(|wh| wh.get("Saturday"))
        .map(|h| format!("{}-{}", h.start, h.end))
        .unwrap_or_default();
    let wh_sun = working_hours
        .and_then(|wh| wh.get("Sunday"))
        .map(|h| format!("{}-{}", h.start, h.end))
        .unwrap_or_default();

    let mut profile_options = String::new();
    let current_profile_id = working_hours_profile_id.unwrap_or("");
    for profile in profiles {
        let selected = if profile.id == current_profile_id {
            "selected"
        } else {
            ""
        };
        profile_options.push_str(&format!(
            "<option value='{}' {}>{}</option>",
            escape_html(&profile.id),
            selected,
            escape_html(&profile.name)
        ));
    }

    format!(
        "<div class=\'schedule-row flex flex-col gap-3 p-4 border border-gray-200 rounded-md bg-white'>\
            <div class='flex flex-wrap items-end gap-3 w-full'>\
                <div class='w-full sm:w-auto flex-1'>\
                    <label class='block text-xs font-medium text-gray-700 mb-1'>Type</label>\
                    <select class='schedule-kind shadow-sm focus:ring-emerald-500 focus:border-emerald-500 block w-full sm:text-sm border-gray-300 rounded-md border p-2 bg-gray-50'>\
                        <option value='interval' {}>Interval</option>\
                        <option value='once' {}>Once</option>\
                        <option value='daily' {}>Daily</option>\
                        <option value='weekly' {}>Weekly</option>\
                        <option value='monthly' {}>Monthly</option>\
                    </select>\
                </div>\
                <div class='schedule-interval w-full sm:w-auto flex-1 {}'>\
                    <label class='block text-xs font-medium text-gray-700 mb-1'>Every</label>\
                    <select class='interval-value shadow-sm focus:ring-emerald-500 focus:border-emerald-500 block w-full sm:text-sm border-gray-300 rounded-md border p-2'>\
                        {}\
                    </select>\
                </div>\
                <div class='schedule-once w-full sm:w-auto flex-1 {}'>\
                    <label class='block text-xs font-medium text-gray-700 mb-1'>At</label>\
                    <input class='once-value shadow-sm focus:ring-emerald-500 focus:border-emerald-500 block w-full sm:text-sm border-gray-300 rounded-md border p-2' type='datetime-local' value='{}'>\
                </div>\
                <div class='schedule-daily w-full sm:w-auto flex-1 {}'>\
                    <label class='block text-xs font-medium text-gray-700 mb-1'>Times</label>\
                    <div class='daily-times-container flex flex-wrap gap-2 mb-2'></div>\
                    <button type='button' class='add-daily-time-btn inline-flex items-center px-2 py-1 border border-gray-300 text-xs font-medium rounded shadow-sm text-gray-700 bg-white hover:bg-gray-50 focus:outline-none'>+ Add Time</button>\
                    <input type='hidden' class='daily-value' value='{}'>\
                </div>\
                <div class='schedule-weekly w-full sm:w-auto flex-1 {}'>\
                    <label class='block text-xs font-medium text-gray-700 mb-1'>Day and Time</label>\
                    <div class='flex gap-2'>\
                        <select class='weekly-day shadow-sm focus:ring-emerald-500 focus:border-emerald-500 block w-full sm:text-sm border-gray-300 rounded-md border p-2'>\
                            <option value='Monday'>Monday</option>\
                            <option value='Tuesday'>Tuesday</option>\
                            <option value='Wednesday'>Wednesday</option>\
                            <option value='Thursday'>Thursday</option>\
                            <option value='Friday'>Friday</option>\
                            <option value='Saturday'>Saturday</option>\
                            <option value='Sunday'>Sunday</option>\
                        </select>\
                        <input class='weekly-time shadow-sm focus:ring-emerald-500 focus:border-emerald-500 block w-full sm:text-sm border-gray-300 rounded-md border p-2' type='time'>\
                        <input class='weekly-value' type='hidden' value='{}'>\
                    </div>\
                </div>\
                <div class='schedule-monthly w-full sm:w-auto flex-1 {}'>\
                    <label class='block text-xs font-medium text-gray-700 mb-1'>Day and Time (1-31 or -1)</label>\
                    <div class='flex gap-2'>\
                        <input class='monthly-day shadow-sm focus:ring-emerald-500 focus:border-emerald-500 block w-full sm:text-sm border-gray-300 rounded-md border p-2' type='number' min='-1' max='31' placeholder='1'>\
                        <input class='monthly-time shadow-sm focus:ring-emerald-500 focus:border-emerald-500 block w-full sm:text-sm border-gray-300 rounded-md border p-2' type='time'>\
                        <input class='monthly-value' type='hidden' value='{}'>\
                    </div>\
                </div>\
                <div class='schedule-st w-full sm:w-auto flex-1 {}'>\
                  <label class='block text-xs font-medium text-gray-700 mb-1'>Start Time (Optional)</label>\
                  <input class='st-value shadow-sm focus:ring-emerald-500 focus:border-emerald-500 block w-full sm:text-sm border-gray-300 rounded-md border p-2' type='time' value='{}'>\
                </div>\
                <div>\
                    <button type='button' class='remove-schedule inline-flex items-center p-2 border border-transparent rounded-md shadow-sm text-white bg-red-600 hover:bg-red-700 focus:outline-none'>\
                        <svg class='h-4 w-4' fill='none' stroke='currentColor' viewBox='0 0 24 24'><path stroke-linecap='round' stroke-linejoin='round' stroke-width='2' d='M19 7l-.867 12.142A2 2 0 0116.138 21H7.862a2 2 0 01-1.995-1.858L5 7m5 4v6m4-6v6m1-10V4a1 1 0 00-1-1h-4a1 1 0 00-1 1v3M4 7h16'></path></svg>\
                    </button>\
                </div>\
            </div>\
            <div class='schedule-wh w-full bg-gray-50 p-3 rounded border border-gray-200 {}'>\
               <div class='flex items-center justify-between mb-2'>\
                   <span class='text-xs font-medium text-gray-700'>Working Hours (Optional, e.g. 09:00-17:00)</span>\
               </div>\
               <div class='mb-2'>\
                   <label class='block text-xs font-medium text-gray-700 mb-1'>Working Hours Profile</label>\
                   <select name='schedule_wh_profile_{}' class='schedule-wh-profile shadow-sm focus:ring-emerald-500 focus:border-emerald-500 block w-full sm:text-sm border-gray-300 rounded-md border p-2 bg-white'>\
                       <option value=''>Custom (Use days below)</option>\
                       {}\
                   </select>\
               </div>\
               <div class='grid grid-cols-1 sm:grid-cols-2 md:grid-cols-3 xl:grid-cols-4 gap-4 text-xs'>\
                   <div><label class='block text-gray-600 mb-1 font-semibold'>Monday</label><div class='flex items-center gap-1'><input type='time' class='wh-mon-start block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='From'><span class='text-gray-400'>-</span><input type='time' class='wh-mon-end block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='To'><input type='hidden' class='wh-mon' value='{}'></div></div>\
                   <div><label class='block text-gray-600 mb-1 font-semibold'>Tuesday</label><div class='flex items-center gap-1'><input type='time' class='wh-tue-start block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='From'><span class='text-gray-400'>-</span><input type='time' class='wh-tue-end block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='To'><input type='hidden' class='wh-tue' value='{}'></div></div>\
                   <div><label class='block text-gray-600 mb-1 font-semibold'>Wednesday</label><div class='flex items-center gap-1'><input type='time' class='wh-wed-start block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='From'><span class='text-gray-400'>-</span><input type='time' class='wh-wed-end block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='To'><input type='hidden' class='wh-wed' value='{}'></div></div>\
                   <div><label class='block text-gray-600 mb-1 font-semibold'>Thursday</label><div class='flex items-center gap-1'><input type='time' class='wh-thu-start block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='From'><span class='text-gray-400'>-</span><input type='time' class='wh-thu-end block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='To'><input type='hidden' class='wh-thu' value='{}'></div></div>\
                   <div><label class='block text-gray-600 mb-1 font-semibold'>Friday</label><div class='flex items-center gap-1'><input type='time' class='wh-fri-start block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='From'><span class='text-gray-400'>-</span><input type='time' class='wh-fri-end block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='To'><input type='hidden' class='wh-fri' value='{}'></div></div>\
                   <div><label class='block text-gray-600 mb-1 font-semibold'>Saturday</label><div class='flex items-center gap-1'><input type='time' class='wh-sat-start block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='From'><span class='text-gray-400'>-</span><input type='time' class='wh-sat-end block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='To'><input type='hidden' class='wh-sat' value='{}'></div></div>\
                   <div><label class='block text-gray-600 mb-1 font-semibold'>Sunday</label><div class='flex items-center gap-1'><input type='time' class='wh-sun-start block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='From'><span class='text-gray-400'>-</span><input type='time' class='wh-sun-end block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='To'><input type='hidden' class='wh-sun' value='{}'></div></div>\
               </div>\
            </div>\
        </div>",
        if kind == "interval" { "selected" } else { "" },
        if kind == "once" { "selected" } else { "" },
        if kind == "daily" { "selected" } else { "" },
        if kind == "weekly" { "selected" } else { "" },
        if kind == "monthly" { "selected" } else { "" },
        interval_hidden,
        {            let opts = vec!["15m", "30m", "1h", "2h", "4h", "8h", "12h", "24h", "2d", "7d"];            let mut found = false;            let mut html = String::new();            for opt in &opts {                if *opt == interval_value {                    html.push_str(&format!("<option value='{}' selected>{}</option>", opt, opt));                    found = true;                } else {                    html.push_str(&format!("<option value='{}'>{}</option>", opt, opt));                }            }            if !found && !interval_value.is_empty() {                html.push_str(&format!("<option value='{}' selected>{}</option>", interval_value, interval_value));            } else if !found && interval_value.is_empty() { html.push_str("<option value='1h' selected>1h</option>"); }            html        },
        once_hidden,
        escape_html(once_value),
        daily_hidden,
        escape_html(daily_value),
        weekly_hidden,
        escape_html(weekly_value),
        monthly_hidden,
        escape_html(monthly_value),
        is_st_hidden,
        escape_html(&start_time_val),
        is_wh_hidden,
        index,
        profile_options,
        escape_html(&wh_mon),
        escape_html(&wh_tue),
        escape_html(&wh_wed),
        escape_html(&wh_thu),
        escape_html(&wh_fri),
        escape_html(&wh_sat),
        escape_html(&wh_sun)
    )
}

#[allow(dead_code)]
pub(crate) fn local_datetime_value(value: &str) -> String {
    if value.is_empty() {
        return String::new();
    }
    if let Ok(dt) = value.parse::<Timestamp>() {
        return dt
            .to_zoned_datetime(TimeZone::system())
            .strftime("%Y-%m-%dT%H:%M")
            .to_string();
    }
    String::new()
}

pub(crate) fn input_field(label: &str, name: &str, value: &str) -> String {
    format!(
        "<label class='block'><span class='text-sm font-semibold text-gray-800'>{}</span><input class='mt-1 w-full rounded border border-gray-300 px-3 py-2 text-sm' type='text' name='{}' value='{}'></label>",
        escape_html(label),
        escape_html(name),
        escape_html(value)
    )
}

#[allow(dead_code)]
pub(crate) fn select_task_type(value: &str) -> String {
    format!(
        "<label class='block'><span class='text-sm font-semibold text-gray-800'>Task Type</span><select id='task-type-select' class='mt-1 w-full rounded border border-gray-300 px-3 py-2 text-sm' name='task_type'><option value='shell_command' {}>Shell Command</option><option value='external_app' {}>External App</option></select></label>",
        if value == "shell_command" { "selected" } else { "" },
        if value == "external_app" { "selected" } else { "" }
    )
}

pub(crate) fn render_redirect_to_dashboard(message: &str) -> String {
    layout(
        "Redirecting",
        &format!(
            "<div class='max-w-xl mx-auto bg-white border border-gray-200 rounded-lg shadow-sm p-6 text-center mt-12'>
                <div class='mx-auto flex items-center justify-center h-12 w-12 rounded-full bg-emerald-100 mb-4'>
                    {}
                </div>
                <h1 class='text-2xl font-bold text-gray-900'>Success</h1>
                <p class='mt-2 text-sm text-gray-500'>Returning to the dashboard...</p>
            </div>
            <script>window.addEventListener('DOMContentLoaded', function() {{ window.redirectToDashboard('{}'); }});</script>",
            icon_check("h-6 w-6 text-emerald-600"),
            js_escape(message)
        ),
    )
}

pub(crate) fn render_error_page(title: &str, message: &str) -> String {
    layout(
        title,
        &format!(
            "<div class='max-w-xl mx-auto bg-white border border-red-200 rounded-lg shadow-sm p-6 mt-12 text-center'>
                <div class='mx-auto flex items-center justify-center h-12 w-12 rounded-full bg-red-100 mb-4'>
                    {}
                </div>
                <h1 class='text-2xl font-bold text-red-800'>{}</h1>
                <p class='mt-3 text-sm text-gray-700 break-words'>{}</p>
                <div class='mt-6'>
                    {}
                </div>
            </div>",
            icon_exclamation_triangle("h-6 w-6 text-red-600"),
            escape_html(title),
            escape_html(message),
            secondary_button("Return to Dashboard", Some("/"), None)
        ),
    )
}

pub(crate) fn render_wh_page(profiles: &[crate::runner::config::WorkingHoursProfile]) -> String {
    let mut rows = String::new();
    for profile in profiles {
        rows.push_str(&format!(
            "<tr>
                <td class='px-6 py-4 whitespace-nowrap text-sm text-gray-900'>{}</td>
                <td class='px-6 py-4 whitespace-nowrap text-sm text-gray-500'>{}</td>
                <td class='px-6 py-4 whitespace-nowrap text-right text-sm font-medium'>
                    <a href='/working-hours/edit/{}' class='text-emerald-600 hover:text-emerald-900'>Edit</a>
                    <span class='text-gray-300 mx-2'>|</span>
                    <form action='/working-hours/delete/{}' method='POST' class='inline' @submit.prevent='if (window.confirm(`Delete profile?`)) $el.submit()'><button type='submit' class='text-red-600 hover:text-red-900'>Delete</button></form>
                </td>
            </tr>",
            escape_html(&profile.name),
            escape_html(&profile.id),
            escape_html(&profile.id),
            escape_html(&profile.id)
        ));
    }

    let body = format!(
        "<div class='px-4 sm:px-6 lg:px-8'>
            <div class='sm:flex sm:items-center'>
                <div class='sm:flex-auto'>
                    <h1 class='text-xl font-semibold text-gray-900'>Working Hours Profiles</h1>
                    <p class='mt-2 text-sm text-gray-700'>Manage reusable working hours definitions.</p>
                </div>
                <div class='mt-4 sm:mt-0 sm:ml-16 sm:flex-none'>
                    <a href='/working-hours/new' class='inline-flex items-center justify-center rounded-md border border-transparent bg-emerald-600 px-4 py-2 text-sm font-medium text-white shadow-sm hover:bg-emerald-700'>Add Profile</a>
                </div>
            </div>
            <div class='mt-8 flex flex-col'>
                <div class='-my-2 -mx-4 overflow-x-auto sm:-mx-6 lg:-mx-8'>
                    <div class='inline-block min-w-full py-2 align-middle md:px-6 lg:px-8'>
                        <div class='overflow-hidden shadow ring-1 ring-black ring-opacity-5 md:rounded-lg'>
                            <table class='min-w-full divide-y divide-gray-300'>
                                <thead class='bg-gray-50'>
                                    <tr>
                                        <th class='px-6 py-3 text-left text-xs font-medium text-gray-500 uppercase tracking-wider'>Name</th>
                                        <th class='px-6 py-3 text-left text-xs font-medium text-gray-500 uppercase tracking-wider'>ID</th>
                                        <th class='px-6 py-3 text-right text-xs font-medium text-gray-500 uppercase tracking-wider'>Actions</th>
                                    </tr>
                                </thead>
                                <tbody class='divide-y divide-gray-200 bg-white'>
                                    {}
                                </tbody>
                            </table>
                        </div>
                    </div>
                </div>
            </div>
        </div>",
        rows
    );
    layout("Working Hours", &body)
}

pub(crate) fn render_wh_edit_page(
    profile: Option<&crate::runner::config::WorkingHoursProfile>,
) -> String {
    let is_new = profile.is_none();
    let action_url = if is_new {
        "/working-hours/create".to_string()
    } else {
        format!("/working-hours/update/{}", profile.unwrap().id)
    };
    let title = if is_new {
        "Create Working Hours Profile"
    } else {
        "Edit Working Hours Profile"
    };
    let id_val = profile.map(|p| p.id.as_str()).unwrap_or("");
    let name_val = profile.map(|p| p.name.as_str()).unwrap_or("");
    let id_readonly = if is_new {
        ""
    } else {
        "readonly class='bg-gray-100'"
    };

    // Add grid for 7 days
    let days = vec![
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ];
    let mut days_html = String::new();

    for day in days {
        let (start, end) = if let Some(p) = profile {
            if let Some(wh) = p.days.get(day) {
                (wh.start.as_str(), wh.end.as_str())
            } else {
                ("", "")
            }
        } else {
            ("", "")
        };

        days_html.push_str(&format!(
            "<div><label class='block text-gray-600 mb-1 font-semibold'>{}</label><div class='flex items-center gap-1'><input type='time' name='{}_start' value='{}' class='block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1'><span class='text-gray-400'>-</span><input type='time' name='{}_end' value='{}' class='block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1'></div></div>",
            day, day, start, day, end
        ));
    }

    let body = format!(
        "<div class='max-w-3xl mx-auto'>
            <form action='{}' method='POST' class='space-y-8 divide-y divide-gray-200'>
                <div class='space-y-8 divide-y divide-gray-200'>
                    <div>
                        <div>
                            <h3 class='text-lg leading-6 font-medium text-gray-900'>{}</h3>
                        </div>
                        <div class='mt-6 grid grid-cols-1 gap-y-6 gap-x-4 sm:grid-cols-6'>
                            <div class='sm:col-span-3'>
                                <label for='id' class='block text-sm font-medium text-gray-700'>Profile ID</label>
                                <div class='mt-1'>
                                    <input type='text' name='id' id='id' required {} value='{}' class='shadow-sm focus:ring-emerald-500 focus:border-emerald-500 block w-full sm:text-sm border-gray-300 rounded-md p-2 border'>
                                </div>
                            </div>
                            <div class='sm:col-span-3'>
                                <label for='name' class='block text-sm font-medium text-gray-700'>Profile Name</label>
                                <div class='mt-1'>
                                    <input type='text' name='name' id='name' required value='{}' class='shadow-sm focus:ring-emerald-500 focus:border-emerald-500 block w-full sm:text-sm border-gray-300 rounded-md p-2 border'>
                                </div>
                            </div>
                            <div class='sm:col-span-6'>
                                <h4 class='text-sm font-medium text-gray-700 mb-2 mt-4 border-b pb-2'>Working Hours (e.g. 09:00 - 17:00)</h4>
                                <div class='grid grid-cols-1 sm:grid-cols-2 md:grid-cols-3 xl:grid-cols-4 gap-4 text-xs'>
                                    {}
                                </div>
                            </div>
                        </div>
                    </div>
                </div>
                <div class='pt-5'>
                    <div class='flex justify-end'>
                        <a href='/working-hours' class='bg-white py-2 px-4 border border-gray-300 rounded-md shadow-sm text-sm font-medium text-gray-700 hover:bg-gray-50 focus:outline-none focus:ring-2 focus:ring-offset-2 focus:ring-emerald-500'>Cancel</a>
                        <button type='submit' class='ml-3 inline-flex justify-center py-2 px-4 border border-transparent shadow-sm text-sm font-medium rounded-md text-white bg-emerald-600 hover:bg-emerald-700 focus:outline-none focus:ring-2 focus:ring-offset-2 focus:ring-emerald-500'>Save Profile</button>
                    </div>
                </div>
            </form>
        </div>",
        action_url, title, id_readonly, escape_html(id_val), escape_html(name_val), days_html
    );
    layout(title, &body)
}

fn is_wxcc_handler_row(app: &crate::runner::config::RegisteredApp) -> bool {
    std::path::Path::new(&app.executable_path)
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|name| {
            name.eq_ignore_ascii_case("wxcc_handler.exe")
                || name.eq_ignore_ascii_case("wxcc_handler")
        })
}

pub(crate) fn render_apps_page(apps: &[crate::runner::config::RegisteredApp]) -> String {
    let mut rows = String::new();
    if apps.is_empty() {
        rows = "<tr><td colspan='5' class='px-6 py-12 text-center text-gray-500'>No applications registered.</td></tr>".to_string();
    } else {
        for app in apps {
            rows.push_str(&format!(
                "<tr>
                    <td class='px-6 py-4 whitespace-nowrap text-sm font-medium text-gray-900'>{}</td>
                    <td class='px-6 py-4 whitespace-nowrap text-sm text-gray-500'>{}</td>
                    <td class='px-6 py-4 whitespace-nowrap text-xs font-mono text-gray-500'>{}</td>
                    <td class='px-6 py-4 whitespace-nowrap text-xs font-mono text-gray-500'>{}</td>
                    <td class='px-6 py-4 whitespace-nowrap text-sm font-medium'>
                        <a href='/apps/edit/{}' class='text-emerald-600 hover:text-emerald-900 mr-4 inline-flex items-center'>{} Edit</a>
                        <form method='POST' action='/apps/delete/{}' class='inline' @submit.prevent='if (window.confirm(`Delete this app?`)) $el.submit()'><button type='submit' class='text-red-600 hover:text-red-900 inline-flex items-center'>{} Delete</button></form>
                        {}
                    </td>
                </tr>",
                escape_html(&app.name),
                escape_html(&app.id),
                escape_html(&app.executable_path),
                escape_html(&app.config_path),
                escape_html(&app.id),
                icon_edit("w-4 h-4 mr-1"),
                escape_html(&app.id),
                icon_trash("w-4 h-4 mr-1"),
                if is_wxcc_handler_row(app) {
                    format!("<form method='post' action='/apps/wxcc/login/{}' class='inline-block ml-3'><button type='submit' class='text-blue-600 hover:text-blue-900'>Login</button></form>", urlencoding::encode(&app.id))
                } else {
                    String::new()
                },
            ));
        }
    }

    let header = page_header(
        "Registered Applications",
        "Manage external applications that can be scheduled as tasks.",
        &secondary_button("Back to Dashboard", Some("/"), None),
    );

    let table_html = format!(
        "<div class='overflow-x-auto'>
            <table class='min-w-full divide-y divide-gray-200'>
                <thead class='bg-gray-50'><tr>
                    <th scope='col' class='px-6 py-3 text-left text-xs font-medium text-gray-500 uppercase tracking-wider'>Name</th>
                    <th scope='col' class='px-6 py-3 text-left text-xs font-medium text-gray-500 uppercase tracking-wider'>ID</th>
                    <th scope='col' class='px-6 py-3 text-left text-xs font-medium text-gray-500 uppercase tracking-wider'>Executable</th>
                    <th scope='col' class='px-6 py-3 text-left text-xs font-medium text-gray-500 uppercase tracking-wider'>Config Path</th>
                    <th scope='col' class='px-6 py-3 text-left text-xs font-medium text-gray-500 uppercase tracking-wider'>Actions</th>
                </tr></thead>
                <tbody class='bg-white divide-y divide-gray-200'>{}</tbody>
            </table>
        </div>",
        rows
    );

    let list_card = card("App List", &table_html, None);

    let form_html = format!(
        "<form method='post' action='/apps/create'>
            <div class='grid grid-cols-1 gap-y-6 gap-x-4 sm:grid-cols-2'>
                <div class='sm:col-span-1'>{}</div>
                <div class='sm:col-span-1'>{}</div>
                <div class='sm:col-span-2'>{}</div>
                <div class='sm:col-span-2'>{}</div>
                <div class='sm:col-span-2'>{}</div>
            </div>
            <div class='mt-6 pt-5 border-t border-gray-200 flex justify-end'>
                {}
            </div>
        </form>",
        input_field("Name", "name", ""),
        input_field("App ID", "id", ""),
        input_field("Executable Path (e.g. tasker.exe)", "executable_path", ""),
        input_field("Config Path (Optional override)", "config_path", ""),
        crate::runner::gui::components::checkbox(
            "allow_concurrent_tasks_new",
            "allow_concurrent_tasks",
            "Allow concurrent tasks (disable to prevent multiple tasks from running this app simultaneously)",
            false,
        ),
        primary_button("Register App", None, Some(&icon_plus("w-4 h-4 mr-2")))
    );

    let register_card = card("Register New App", &form_html, None);

    layout(
        "Registered Apps",
        &format!(
            "{}<div class='space-y-8'>{}<div class='max-w-4xl'>{}</div></div>",
            header, list_card, register_card
        ),
    )
}

pub(crate) fn render_app_edit_page(app: &crate::runner::config::RegisteredApp) -> String {
    let form_html = format!(
        "<form action='/apps/update/{}' method='POST'>
            <div class='space-y-6'>
                {}
                {}
                {}
                {}
            </div>
            <div class='mt-8 pt-5 border-t border-gray-200 flex justify-end space-x-3'>
                {}
                {}
            </div>
        </form>",
        escape_html(&app.id),
        input_field("Name", "name", &app.name),
        input_field("Executable Path", "executable_path", &app.executable_path),
        input_field("Config Path", "config_path", &app.config_path),
        crate::runner::gui::components::checkbox(
            "allow_concurrent_tasks_edit",
            "allow_concurrent_tasks",
            "Allow concurrent tasks (disable to prevent multiple tasks from running this app simultaneously)",
            app.allow_concurrent_tasks,
        ),
        secondary_button("Cancel", Some("/apps"), None),
        primary_button("Update App", None, Some(&icon_check("w-4 h-4 mr-2")))
    );

    layout(
        "Edit App",
        &format!(
            "{}<div class='max-w-2xl mx-auto'>{}</div>",
            page_header(&format!("Edit {}", app.name), "", ""),
            card("Application Details", &form_html, None)
        ),
    )
}

pub(crate) fn human_schedule(schedule: &TaskSchedule) -> String {
    match schedule {
        TaskSchedule::Interval {
            every_seconds,
            working_hours,
            start_time,
            ..
        } => {
            let mut s = format!("Every {}", compact_duration(*every_seconds));
            if let Some(st) = start_time {
                if !st.is_empty() {
                    s.push_str(&format!(" (st: {})", st));
                }
            }
            if working_hours.is_some() {
                s.push_str(" (wh)");
            }
            s
        }
        TaskSchedule::DailyTimes { times, .. } => format!("Daily at {}", times.join(", ")),
        TaskSchedule::Weekly {
            day_of_week,
            at_time,
            ..
        } => format!("Weekly on {} at {}", day_of_week, at_time),
        TaskSchedule::Monthly {
            day_of_month,
            at_time,
            ..
        } => format!("Monthly on day {} at {}", day_of_month, at_time),
        TaskSchedule::Once { .. } => "Run Once".to_string(),
    }
}

#[cfg(test)]
mod working_hours_profile_ui_tests {
    use super::*;

    #[test]
    fn schedule_editor_embeds_working_hours_profiles_for_client_side_selection() {
        let profiles = vec![crate::runner::config::WorkingHoursProfile {
            id: "WeekDays_7~12".to_string(),
            name: "WeekDays 7~12".to_string(),
            days: std::collections::HashMap::from([(
                "Monday".to_string(),
                crate::runner::config::WorkingHours {
                    start: "07:00".to_string(),
                    end: "23:59".to_string(),
                },
            )]),
        }];

        let html = schedule_editor_html(None, &profiles);

        assert!(html.contains("id='schedule-rows'"));
        assert!(html.contains("data-profiles="));
        assert!(html.contains("WeekDays_7~12"));
        assert!(html.contains("07:00"));
        assert!(html.contains("23:59"));
        assert!(
            !html.contains("\\\n"),
            "schedule editor must not emit literal backslash-newline sequences"
        );
    }
}

#[cfg(test)]
mod run_all_button_tests {
    use super::*;

    #[test]
    fn run_all_now_uses_post_form() {
        let html = run_all_now_button();
        assert!(html.contains("method='POST'"));
        assert!(html.contains("action='/run-all'"));
        assert!(html.contains("type='submit'"));
        assert!(!html.contains("<a "));
    }

    #[test]
    fn waiting_for_app_is_displayed_even_after_task_leaves_running_ids() {
        let task = RunnerTask {
            id: "waiting_task".to_string(),
            name: "Waiting task".to_string(),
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
        let status = crate::runner::engine::RunnerStatus {
            running_tasks_count: 0,
            queued_tasks_count: 1,
            running_task_ids: Vec::new(),
            queued_task_ids: vec!["waiting_task".to_string()],
            last_error: String::new(),
            last_task_id: String::new(),
            last_run_at: String::new(),
            waiting_for_app: std::collections::HashMap::from([(
                "waiting_task".to_string(),
                "CRM".to_string(),
            )]),
        };

        let html = render_task_row(&task, &status);
        assert!(html.contains("Waiting for CRM"));
    }

    #[test]
    fn registered_wxcc_handler_displays_login_button_only_for_wxcc() {
        let wxcc = crate::runner::config::RegisteredApp {
            id: "wxcc-app".to_string(),
            name: "Webex Contact Center Handler".to_string(),
            executable_path: "C:/apps/wxcc_handler.exe".to_string(),
            config_path: "C:/apps/wxcc_config.json".to_string(),
            plugin_api_version: Some(1),
            allow_concurrent_tasks: false,
        };
        let other = crate::runner::config::RegisteredApp {
            id: "other-app".to_string(),
            name: "Other App".to_string(),
            executable_path: "C:/apps/other.exe".to_string(),
            config_path: String::new(),
            plugin_api_version: None,
            allow_concurrent_tasks: false,
        };
        let html = render_apps_page(&[wxcc, other]);
        assert!(html.contains("action='/apps/wxcc/login/wxcc-app'"));
        assert_eq!(html.matches(">Login</button>").count(), 1);
    }
}

pub(crate) fn render_crm_manager_page() -> String {
    let content = r#"
<section x-data="crmManager()" class="w-full min-w-0 space-y-6">
  <div class="flex flex-wrap items-center justify-between gap-3">
    <div>
      <h2 class="text-2xl font-bold text-gray-900">CRM Manager</h2>
      <p class="mt-1 text-sm text-gray-500">Manage and inspect CRM, Webex organization, and Contact Center inventories.</p>
    </div>
    <div class="flex gap-2">
      <button type="button" @click="refresh()" :disabled="loading" class="rounded-md bg-emerald-600 px-4 py-2 text-sm font-semibold text-white disabled:opacity-50">Refresh</button>
      <button type="button" @click="clearCrmCache()" :disabled="cacheBusy" class="rounded-md border border-amber-300 bg-amber-50 px-4 py-2 text-sm font-semibold text-amber-800 disabled:opacity-50" x-text="cacheBusy ? 'Clearing Cache…' : 'Clear CRM Cache'"></button>
      <button type="button" @click="clearSelectedCrmCache()" :disabled="cacheBusy" class="rounded-md border border-gray-300 bg-white px-4 py-2 text-sm font-semibold text-gray-700 disabled:opacity-50">Clear Selected</button>
      <button type="button" @click="exportCurrent()" :disabled="loading" class="rounded-md border border-gray-300 bg-white px-4 py-2 text-sm font-semibold text-gray-700">Export CSV</button>
    </div>
  </div>

  <div x-show="error" x-text="error" role="alert" class="rounded-md border border-red-200 bg-red-50 p-3 text-sm text-red-700"></div>
  <div class="grid grid-cols-1 gap-3 sm:grid-cols-3">
    <div class="rounded-lg border border-gray-200 bg-white p-4"><div class="text-xs text-gray-500">CRM users</div><div class="mt-1 text-2xl font-semibold" x-text="crmUsers.length"></div></div>
    <div class="rounded-lg border border-gray-200 bg-white p-4"><div class="text-xs text-gray-500">Webex users</div><div class="mt-1 text-2xl font-semibold" x-text="webexUsers.length"></div></div>
    <div class="rounded-lg border border-gray-200 bg-white p-4"><div class="text-xs text-gray-500">WxCC agents</div><div class="mt-1 text-2xl font-semibold" x-text="wxccUsers.length"></div></div>
  </div>

  <div class="flex flex-wrap gap-1 border-b border-gray-200" role="tablist" aria-label="CRM Manager sections">
    <template x-for="tab in managerTabs" :key="tab.id">
      <button type="button" role="tab" @click="selectManagerTab(tab.id)"
        :aria-selected="mainTab===tab.id"
        :class="mainTab===tab.id ? 'border-b-2 border-emerald-600 text-emerald-700 bg-emerald-50' : 'text-gray-500 hover:bg-gray-50'"
        class="px-3 py-3 text-sm font-semibold whitespace-nowrap">
        <span x-text="tab.label"></span>
      </button>
    </template>
  </div>

  <section x-show="mainTab==='rules'" x-cloak class="rounded-lg border border-gray-200 bg-white p-5">
    <div class="flex flex-wrap items-center justify-between gap-3"><div><h3 class="text-lg font-semibold text-gray-900">Assignment Rules</h3><p class="mt-1 text-sm text-gray-500">V6 assignment-rule-groups API with paginated inventory and route details.</p></div><div class="flex gap-2"><input type="search" x-model="ruleSearch" placeholder="Filter rules" class="w-56 rounded border border-gray-300 px-3 py-2 text-sm"><button type="button" @click="loadTab('rules', true)" class="rounded bg-slate-100 px-3 py-2 text-sm">Refresh</button></div></div>
    <div class="mt-3 grid grid-cols-1 gap-2 sm:grid-cols-2 lg:grid-cols-4">
      <label class="text-xs text-gray-600">Branch<select multiple x-model="ruleFilters.branchIds" class="mt-1 min-h-20 w-full rounded border px-2 py-2"><template x-for="branch in masterMenus.branches" :key="branch.id"><option :value="branch.id" x-text="branch.name"></option></template></select></label>
      <label class="text-xs text-gray-600">Category<select x-model="ruleFilters.categoryId" class="mt-1 w-full rounded border px-2 py-2"><option value="">All categories</option><template x-for="item in masterMenus.categories" :key="item.id"><option :value="item.id" x-text="item.name"></option></template></select></label>
      <label class="text-xs text-gray-600">Type<select x-model="ruleFilters.typeId" class="mt-1 w-full rounded border px-2 py-2"><option value="">All types</option><template x-for="item in masterMenus.types" :key="item.id"><option :value="item.id" x-text="item.name"></option></template></select></label>
      <label class="text-xs text-gray-600">Subtype<select x-model="ruleFilters.subtypeId" class="mt-1 w-full rounded border px-2 py-2"><option value="">All subtypes</option><template x-for="item in masterMenus.subtypes" :key="item.id"><option :value="item.id" x-text="item.name"></option></template></select></label>
    </div>
    <div x-show="error" x-text="error" class="mt-3 text-sm text-red-700"></div>
    <div class="mt-4 rounded-md border border-gray-200 p-4">
      <h4 class="text-sm font-semibold text-gray-800">Create Assignment Rule</h4>
      <div class="mt-3 grid grid-cols-1 gap-3 md:grid-cols-4">
        <label class="text-xs text-gray-600">Branches (multi-select)<select multiple x-model="newRuleForm.branchIds" class="mt-1 block min-h-24 w-full rounded border px-2 py-2"><template x-for="branch in masterMenus.branches" :key="branch.id"><option :value="branch.id" x-text="branch.name"></option></template></select></label>
        <label class="text-xs text-gray-600">Type<select x-model="newRuleForm.type" class="mt-1 block w-full rounded border px-2 py-2"><option value="">Select type</option><template x-for="item in masterMenus.types" :key="item.id"><option :value="item.id" x-text="item.name"></option></template></select></label>
        <label class="text-xs text-gray-600">Sub Type<select x-model="newRuleForm.subtype" class="mt-1 block w-full rounded border px-2 py-2"><option value="">Select subtype</option><template x-for="item in ruleSubtypes()" :key="item.id"><option :value="item.id" x-text="item.name"></option></template></select></label>
        <label class="text-xs text-gray-600">Category<select x-model="newRuleForm.category" @change="onRuleCategoryChange()" class="mt-1 block w-full rounded border px-2 py-2"><option value="">Select category</option><template x-for="item in ruleCategories()" :key="item.id"><option :value="item.id" x-text="item.name"></option></template></select></label>
      </div>
      <div class="mt-3 space-y-2"><template x-for="(route,index) in newRuleForm.routes" :key="index"><div class="grid grid-cols-1 gap-2 md:grid-cols-4">
        <select x-model="route.team_id" class="rounded border px-2 py-2 text-xs"><option value="">Select team</option><template x-for="team in masterMenus.teams" :key="team.id"><option :value="team.id" x-text="team.name"></option></template></select>
        <input x-model="route.department" class="rounded border px-2 py-2 text-xs" placeholder="Department (ALL)">
        <input x-model="route.priority" class="rounded border px-2 py-2 text-xs" placeholder="Priority (ALL)">
        <button type="button" @click="removeRuleRoute(index)" class="text-xs text-red-700 underline">Remove route</button>
      </div></template></div>
      <div class="mt-3 flex gap-2"><button type="button" @click="addRuleRoute()" class="rounded bg-slate-100 px-3 py-2 text-xs">Add route</button><button type="button" @click="createAssignmentRule()" class="rounded bg-emerald-700 px-3 py-2 text-xs font-semibold text-white">Create rule</button></div>
    </div>
    <div class="mt-3 flex flex-wrap gap-2"><button type="button" @click="exportRulesCsv()" class="rounded border px-3 py-2 text-xs">Export CSV</button><button type="button" @click="resetTableState('rules')" class="rounded border px-3 py-2 text-xs">Reset Filters & Sort</button><button type="button" @click="loadTab('rules', true)" class="rounded border px-3 py-2 text-xs">Refresh</button></div>
    <div class="mt-4 overflow-x-auto"><table class="min-w-full divide-y divide-gray-200 text-xs"><thead><tr class="text-left text-gray-500"><th class="p-2"><button type="button" @click="toggleSort('rules','group_order')">Order <span x-text="sortLabel('rules','group_order')"></span></button></th><th class="p-2"><button type="button" @click="toggleSort('rules','branch')">Branch <span x-text="sortLabel('rules','branch')"></span></button></th><th class="p-2"><button type="button" @click="toggleSort('rules','category')">Category <span x-text="sortLabel('rules','category')"></span></button></th><th class="p-2"><button type="button" @click="toggleSort('rules','type')">Type <span x-text="sortLabel('rules','type')"></span></button></th><th class="p-2"><button type="button" @click="toggleSort('rules','subtype')">Sub Type <span x-text="sortLabel('rules','subtype')"></span></button></th><th class="p-2">Routes</th><th class="p-2"></th></tr></thead><tbody><template x-for="rule in visibleAssignmentRules" :key="rule.id"><tr class="border-t"><td class="p-2" x-text="rule.group_order"></td><td class="p-2" x-text="rule.branch"></td><td class="p-2" x-text="rule.category?.name || rule.category"></td><td class="p-2" x-text="rule.type?.name || rule.type"></td><td class="p-2" x-text="rule.subtype?.name || rule.subtype"></td><td class="p-2" x-text="rule.route_count"></td><td class="p-2"><button type="button" @click="openRuleDetails(rule)" class="text-emerald-700 underline">Routes</button></td></tr></template></tbody></table></div>
    <div x-show="ruleDetail" class="mt-4 rounded-md border border-gray-200 p-3">
      <h4 class="text-sm font-semibold">Assignment Rule Routes</h4>
      <textarea x-model="ruleRoutesJson" rows="8" class="mt-2 w-full rounded border border-gray-300 p-2 font-mono text-xs"></textarea>
      <button type="button" @click="saveRuleDetailRoutes()" class="mt-2 rounded bg-emerald-700 px-3 py-2 text-xs font-semibold text-white">Save routes</button>
    </div>
  </section>
  <section x-show="mainTab==='forms'" x-cloak class="rounded-lg border border-gray-200 bg-white p-5">
    <div class="flex flex-wrap items-center justify-between gap-3"><div><h3 class="text-lg font-semibold text-gray-900">Facebook Forms</h3><p class="mt-1 text-sm text-gray-500">V6 profile-page/forms endpoint with enable/disable and branch PATCH operations.</p></div><div class="flex gap-2"><input type="search" x-model="formSearch" placeholder="Filter forms" class="w-56 rounded border border-gray-300 px-3 py-2 text-sm"><button type="button" @click="loadTab('forms', true)" class="rounded bg-slate-100 px-3 py-2 text-sm">Refresh</button></div></div>
    <div class="mt-3 grid grid-cols-1 gap-2 sm:grid-cols-3">
      <label class="text-xs text-gray-600">Branch<select x-model="formFilters.branchId" class="mt-1 w-full rounded border px-2 py-2"><option value="">All branches</option><template x-for="branch in masterMenus.branches" :key="branch.id"><option :value="branch.id" x-text="branch.name"></option></template></select></label>
      <label class="text-xs text-gray-600">Status<select x-model="formFilters.status" class="mt-1 w-full rounded border px-2 py-2"><option value="">All statuses</option><option value="active">Active</option><option value="archived">Archived</option></select></label>
      <label class="text-xs text-gray-600">Enabled<select x-model="formFilters.enabled" class="mt-1 w-full rounded border px-2 py-2"><option value="">All</option><option value="true">Enabled</option><option value="false">Disabled</option></select></label>
    </div>
    <div x-show="error" x-text="error" class="mt-3 text-sm text-red-700"></div>
    <div class="mt-3 flex flex-wrap gap-2"><button type="button" @click="exportFormsCsv()" class="rounded border px-3 py-2 text-xs">Export CSV</button><button type="button" @click="resetTableState('forms')" class="rounded border px-3 py-2 text-xs">Reset Filters & Sort</button><button type="button" @click="loadTab('forms', true)" class="rounded border px-3 py-2 text-xs">Refresh</button></div>
    <div x-show="selectedFormIds.length > 0" class="mt-3 flex flex-wrap items-center gap-2 rounded border border-gray-200 p-3">
      <span class="text-xs font-semibold" x-text="selectedFormIds.length + ' forms selected'"></span>
      <button type="button" @click="applyFacebookFormsBulk('enable')" :disabled="operationBusy" class="rounded border px-3 py-2 text-xs">Bulk Enable</button>
      <button type="button" @click="applyFacebookFormsBulk('disable')" :disabled="operationBusy" class="rounded border px-3 py-2 text-xs">Bulk Disable</button>
      <select x-model="bulkFormBranchId" class="rounded border px-2 py-2 text-xs"><option value="">No branch</option><template x-for="branch in masterMenus.branches" :key="branch.id"><option :value="branch.id" x-text="branch.name"></option></template></select>
      <button type="button" @click="applyFacebookFormsBulk('branch')" :disabled="operationBusy" class="rounded border px-3 py-2 text-xs">Bulk Set Branch</button>
      <button type="button" @click="selectedFormIds=[]" class="rounded border px-3 py-2 text-xs">Clear Selection</button>
    </div>
    <div class="mt-4 overflow-x-auto"><table class="min-w-full divide-y divide-gray-200 text-xs"><thead><tr class="text-left text-gray-500"><th class="p-2"><input aria-label="Select visible Facebook forms" type="checkbox" @change="selectVisibleForms($event.target.checked)"></th><th class="p-2"><button type="button" @click="toggleSort('forms','form_name')">Form <span x-text="sortLabel('forms','form_name')"></span></button></th><th class="p-2"><button type="button" @click="toggleSort('forms','form_id')">Form ID <span x-text="sortLabel('forms','form_id')"></span></button></th><th class="p-2"><button type="button" @click="toggleSort('forms','status')">Status <span x-text="sortLabel('forms','status')"></span></button></th><th class="p-2">Enabled</th><th class="p-2">Leads</th><th class="p-2">Branch ID</th><th class="p-2">Actions</th></tr></thead><tbody><template x-for="form in visibleFacebookForms" :key="form.form_id"><tr class="border-t"><td class="p-2"><input type="checkbox" :checked="selectedFormIds.includes(form.form_id)" @change="toggleFormSelection(form.form_id, $event.target.checked)" :aria-label="'Select ' + form.form_name"></td><td class="p-2" x-text="form.form_name"></td><td class="p-2" x-text="form.form_id"></td><td class="p-2" x-text="form.status"></td><td class="p-2" x-text="form.is_enabled ? 'Yes' : 'No'"></td><td class="p-2" x-text="form.total_leads"></td><td class="p-2"><select x-model="form._branchDraft" class="w-40 rounded border px-2 py-1"><option value="">No branch</option><template x-for="branch in masterMenus.branches" :key="branch.id"><option :value="branch.id" x-text="branch.name"></option></template></select></td><td class="p-2"><button type="button" @click="toggleFacebookForm(form)" class="mr-2 text-emerald-700 underline" x-text="form.is_enabled ? 'Disable' : 'Enable'"></button><button type="button" @click="saveFacebookFormBranch(form)" class="text-emerald-700 underline">Save branch</button></td></tr></template></tbody></table></div>
  </section>
  <template x-if="mainTab==='tickets' || mainTab==='leads' || mainTab==='calls'">
  <section x-cloak class="rounded-lg border border-gray-200 bg-white p-5">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div><h3 class="text-lg font-semibold text-gray-900" x-text="mainTab==='tickets' ? 'Tickets' : (mainTab==='leads' ? 'Leads' : 'Calls')"></h3><p class="mt-1 text-sm text-gray-500">Complete V6-style inventory: status-based internal pagination with date and branch filters.</p></div>
      <div class="flex items-center gap-3"><span class="text-xs text-gray-500" x-text="visibleRecords.length + ' records'"></span><input type="search" x-model="recordFilter" placeholder="Filter loaded records" class="w-56 rounded-md border border-gray-300 px-3 py-2 text-sm"></div>
    </div>
    <div class="mt-4 grid grid-cols-1 gap-3 md:grid-cols-3">
      <label class="text-xs font-medium text-gray-600">From date<input type="date" x-model="recordFilters[mainTab].from_date" @change="reloadRecords(mainTab)" class="mt-1 block w-full rounded border border-gray-300 px-3 py-2 text-sm"></label>
      <label class="text-xs font-medium text-gray-600">To date<input type="date" x-model="recordFilters[mainTab].to_date" @change="reloadRecords(mainTab)" class="mt-1 block w-full rounded border border-gray-300 px-3 py-2 text-sm"></label>
      <label class="text-xs font-medium text-gray-600">Branches<select multiple x-model="recordFilters[mainTab].branch_ids" @change="reloadRecords(mainTab)" class="mt-1 block min-h-24 w-full rounded border border-gray-300 px-2 py-2"><template x-for="branch in masterMenus.branches" :key="branch.id"><option :value="branch.id" x-text="branch.name"></option></template></select></label>
      <div x-show="mainTab==='tickets'" class="text-xs font-medium text-gray-600"><span>Status</span><div class="mt-1 max-h-24 space-y-1 overflow-auto rounded border p-2"><template x-for="status in ticketStatusOptions" :key="status.id"><label class="flex items-center gap-2"><input type="checkbox" :value="status.id" x-model="recordFilters.tickets.status_ids" @change="reloadRecords('tickets')"><span x-text="status.label"></span></label></template></div></div>
      <div x-show="mainTab==='calls'" class="text-xs font-medium text-gray-600"><span>Call statuses</span><div class="mt-1 space-y-1 rounded border p-2"><template x-for="status in callStatusOptions" :key="status.id"><label class="flex items-center gap-2"><input type="checkbox" :value="status.id" x-model="recordFilters.calls.statuses" @change="reloadRecords('calls')"><span x-text="status.label"></span></label></template></div></div>
    </div>
    <div class="mt-3 grid grid-cols-1 gap-2 md:grid-cols-4">
      <label x-show="mainTab==='tickets' || mainTab==='leads'" class="text-xs text-gray-600">Priority<select x-model="localFilters[mainTab].priorityName" class="mt-1 block w-full rounded border px-2 py-2 text-xs"><option value="">All priorities</option><template x-for="value in recordFilterOptions('priorityName')" :key="value"><option :value="value" x-text="value"></option></template></select></label>
      <label x-show="mainTab==='tickets' || mainTab==='leads'" class="text-xs text-gray-600">Team<select x-model="localFilters[mainTab].teamName" class="mt-1 block w-full rounded border px-2 py-2 text-xs"><option value="">All teams</option><template x-for="value in recordFilterOptions('teamName')" :key="value"><option :value="value" x-text="value"></option></template></select></label>
      <label x-show="mainTab==='tickets' || mainTab==='leads' || mainTab==='calls'" class="text-xs text-gray-600">Agent<select x-model="localFilters[mainTab].assignedUserName" class="mt-1 block w-full rounded border px-2 py-2 text-xs"><option value="">All agents</option><template x-for="value in recordFilterOptions('assignedUserName')" :key="value"><option :value="value" x-text="value"></option></template></select></label>
      <label x-show="mainTab==='leads'" class="text-xs text-gray-600">Lead status<select x-model="localFilters.leads.statusName" class="mt-1 block w-full rounded border px-2 py-2 text-xs"><option value="">All statuses</option><template x-for="value in recordFilterOptions('statusName')" :key="value"><option :value="value" x-text="value"></option></template></select></label>
      <label x-show="mainTab==='leads'" class="text-xs text-gray-600">Form<select x-model="localFilters.leads.formName" class="mt-1 block w-full rounded border px-2 py-2 text-xs"><option value="">All forms</option><template x-for="value in recordFilterOptions('formName')" :key="value"><option :value="value" x-text="value"></option></template></select></label>
      <label x-show="mainTab==='calls'" class="text-xs text-gray-600">Call type<select x-model="localFilters.calls.callType" class="mt-1 block w-full rounded border px-2 py-2 text-xs"><option value="">All call types</option><template x-for="value in recordFilterOptions('callType')" :key="value"><option :value="value" x-text="value"></option></template></select></label>
      <label x-show="mainTab==='calls'" class="text-xs text-gray-600">Event type<select x-model="localFilters.calls.eventType" class="mt-1 block w-full rounded border px-2 py-2 text-xs"><option value="">All event types</option><template x-for="value in recordFilterOptions('eventType')" :key="value"><option :value="value" x-text="value"></option></template></select></label>
      <label x-show="mainTab==='tickets'" class="text-xs text-gray-600">Created by<select x-model="localFilters.tickets.createdByName" class="mt-1 block w-full rounded border px-2 py-2 text-xs"><option value="">All creators</option><template x-for="value in recordFilterOptions('createdByName')" :key="value"><option :value="value" x-text="value"></option></template></select></label>
      <label x-show="mainTab==='tickets' || mainTab==='leads'" class="text-xs text-gray-600">Assignment type<select x-model="localFilters[mainTab].assignmentType" class="mt-1 block w-full rounded border px-2 py-2 text-xs"><option value="">All assignment types</option><template x-for="value in recordFilterOptions('assignmentType')" :key="value"><option :value="value" x-text="value"></option></template></select></label>
      <label x-show="mainTab==='calls'" class="text-xs text-gray-600">Contact / queue status<select x-model="localFilters.calls.contactStatus" class="mt-1 block w-full rounded border px-2 py-2 text-xs"><option value="">All contact statuses</option><template x-for="value in recordFilterOptions('contactStatus')" :key="value"><option :value="value" x-text="value"></option></template></select></label>
      <label x-show="mainTab==='calls'" class="text-xs text-gray-600">Duration range (seconds)<div class="mt-1 flex gap-1"><input aria-label="Minimum duration in seconds" type="number" min="0" x-model="localFilters.calls.minDuration" placeholder="Min" class="min-w-0 w-1/2 rounded border px-2 py-2 text-xs"><input aria-label="Maximum duration in seconds" type="number" min="0" x-model="localFilters.calls.maxDuration" placeholder="Max" class="min-w-0 w-1/2 rounded border px-2 py-2 text-xs"></div></label>
    </div>
    <div x-show="recordLoading[mainTab]" class="mt-4 text-sm text-gray-500">Loading CRM records…</div>
    <div x-show="error" x-text="error" role="alert" class="mt-3 rounded-md border border-red-200 bg-red-50 p-3 text-sm text-red-700"></div>
    <div class="mt-3 flex flex-wrap gap-2">
      <button type="button" @click="exportRecordsCsv()" class="rounded border px-3 py-2 text-xs">Export CSV</button>
      <button type="button" @click="resetTableState(mainTab)" class="rounded border px-3 py-2 text-xs">Reset Filters & Sort</button>
      <button type="button" @click="reloadRecords(mainTab)" :disabled="recordLoading[mainTab]" class="rounded border px-3 py-2 text-xs disabled:opacity-50">Refresh</button>
    </div>
    <div x-show="(mainTab==='tickets' && selectedTicketIds.length>0) || (mainTab==='calls' && selectedCallIds.length>0)" class="mt-3 flex flex-wrap items-center gap-2 rounded border border-gray-200 bg-gray-50 p-3">
      <span class="text-xs font-semibold" x-text="(mainTab==='tickets' ? selectedTicketIds.length : selectedCallIds.length) + ' selected'"></span>
      <button x-show="mainTab==='tickets'" type="button" @click="openBulkTicketModal()" class="rounded bg-blue-700 px-3 py-2 text-xs font-semibold text-white">Bulk Update Tickets</button>
      <button x-show="mainTab==='calls'" type="button" @click="openBulkCallModal()" class="rounded bg-blue-700 px-3 py-2 text-xs font-semibold text-white">Bulk Update Calls</button>
      <button type="button" @click="mainTab==='tickets' ? selectedTicketIds=[] : selectedCallIds=[]" class="rounded border px-3 py-2 text-xs">Clear Selection</button>
    </div>
    <div class="mt-4 overflow-x-auto" x-show="!recordLoading[mainTab] && visibleRecords.length">
      <table class="min-w-full divide-y divide-gray-200 text-xs">
        <thead class="bg-gray-50 text-left uppercase tracking-wide text-gray-500"><tr><th x-show="mainTab==='tickets' || mainTab==='calls'" class="px-3 py-3"><input type="checkbox" aria-label="Select visible records" @change="selectVisibleRecords(mainTab,$event.target.checked)" :checked="visibleRecords.length>0 && visibleRecords.every(record => (mainTab==='tickets' ? selectedTicketIds : selectedCallIds).includes(record.id))"></th><template x-for="column in recordColumns" :key="column"><th class="whitespace-nowrap px-3 py-3"><button type="button" @click="toggleSort(mainTab,column)" x-text="column + ' ' + sortLabel(mainTab,column)"></button></th></template><th x-show="mainTab==='calls'" class="px-3 py-3">Actions</th></tr></thead>
        <tbody class="divide-y divide-gray-100"><template x-for="(record,index) in visibleRecords" :key="record.id || record._id || index"><tr class="hover:bg-gray-50"><td x-show="mainTab==='tickets' || mainTab==='calls'" class="px-3 py-2"><input type="checkbox" :checked="(mainTab==='tickets' ? selectedTicketIds : selectedCallIds).includes(record.id)" @change="toggleRecordSelection(mainTab,record.id,$event.target.checked)" :aria-label="'Select ' + (record.displayId || record.callId || record.id)"></td><template x-for="column in recordColumns" :key="column"><td class="max-w-xs whitespace-nowrap px-3 py-2 text-gray-700" x-text="typeof record[column] === 'object' && record[column] !== null ? JSON.stringify(record[column]) : (record[column] ?? '')"></td></template><td x-show="mainTab==='calls'" class="px-3 py-2"><button type="button" @click="openRecordDetails(record)" class="text-blue-700 hover:underline">Details</button></td></tr></template></tbody>
      </table>
    </div>
    <div x-show="!recordLoading[mainTab] && visibleRecords.length===0" class="mt-4 rounded-md border border-gray-200 p-6 text-center text-sm text-gray-500">No records returned. Check CRM.exe registration, GUI mode, authentication, and configured date range.</div>
  </section>
  </template>

    <div x-show="bulkTicketModal.open" x-cloak @click.self="if(!bulkTicketModal.running) bulkTicketModal.open=false" class="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4">
      <div class="max-h-[90vh] w-full max-w-xl overflow-auto rounded-lg bg-white p-5 shadow-xl">
        <div class="mb-4 flex items-center justify-between border-b pb-3"><h3 class="text-lg font-semibold">Bulk Update <span x-text="selectedTicketIds.length"></span> Selected Ticket(s)</h3><button type="button" @click="bulkTicketModal.open=false" :disabled="bulkTicketModal.running" class="rounded border px-3 py-1 text-xs">Close</button></div>
        <p class="mb-3 text-xs text-gray-600">Uses the stable V6 bulk-ticket endpoint. Select at least one field to update.</p>
        <div class="grid grid-cols-1 gap-3 md:grid-cols-2">
          <label class="text-xs font-medium">Target Status<select x-model="bulkTicketModal.statusId" class="mt-1 block w-full rounded border px-2 py-2"><option value="">Do not change</option><template x-for="status in ticketStatusOptions" :key="status.id"><option :value="status.id" x-text="status.label"></option></template></select></label>
          <label class="text-xs font-medium">Assigned Team<select x-model="bulkTicketModal.teamId" class="mt-1 block w-full rounded border px-2 py-2"><option value="">Do not change</option><template x-for="team in masterMenus.teams" :key="team.id"><option :value="team.id" x-text="team.name"></option></template></select></label>
          <label class="text-xs font-medium">Batch size (1–500)<input type="number" min="1" max="500" x-model.number="bulkTicketModal.batchSize" class="mt-1 block w-full rounded border px-2 py-2"></label>
          <label class="flex items-center gap-2 self-end text-xs"><input type="checkbox" x-model="bulkTicketModal.clearAgentOnTeamChange"> Clear assigned agent when changing team</label>
        </div>
        <p class="mt-3 text-xs" :class="bulkTicketModal.error ? 'text-red-700' : 'text-gray-700'" x-text="bulkTicketModal.error || bulkTicketModal.summary"></p>
        <div class="mt-4 flex justify-end gap-2 border-t pt-3"><button type="button" @click="bulkTicketModal.open=false" :disabled="bulkTicketModal.running" class="rounded border px-3 py-2 text-xs">Cancel</button><button type="button" @click="submitBulkTicketUpdate()" :disabled="bulkTicketModal.running" class="rounded bg-blue-700 px-4 py-2 text-xs font-semibold text-white" x-text="bulkTicketModal.running ? 'Updating…' : 'Apply Bulk Update'"></button></div>
      </div>
    </div>
    <div x-show="bulkCallModal.open" x-cloak @click.self="if(!bulkCallModal.running) bulkCallModal.open=false" class="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4">
      <div class="max-h-[90vh] w-full max-w-xl overflow-auto rounded-lg bg-white p-5 shadow-xl">
        <div class="mb-4 flex items-center justify-between border-b pb-3"><h3 class="text-lg font-semibold">Bulk Update <span x-text="selectedCallIds.length"></span> Selected Call(s)</h3><button type="button" @click="bulkCallModal.open=false" :disabled="bulkCallModal.running" class="rounded border px-3 py-1 text-xs">Close</button></div>
        <p class="mb-3 text-xs text-gray-600">Links unlinked calls to the first contact matching the phone number and optionally creates an Event for eligible calls.</p>
        <div class="space-y-3 text-xs">
          <label class="flex items-center gap-2 font-semibold"><input type="checkbox" x-model="bulkCallModal.linkContact"> Link call to first matching contact by phone</label>
          <label class="flex items-center gap-2 pl-6"><input type="checkbox" x-model="bulkCallModal.createIfMissingContact" :disabled="!bulkCallModal.linkContact"> Create a contact if no match is found</label>
          <div x-show="bulkCallModal.linkContact && bulkCallModal.createIfMissingContact" class="grid grid-cols-1 gap-2 rounded border bg-gray-50 p-3 md:grid-cols-2">
            <label>First Name<input x-model="bulkCallModal.firstName" class="mt-1 block w-full rounded border px-2 py-2"></label><label>Last Name<input x-model="bulkCallModal.lastName" class="mt-1 block w-full rounded border px-2 py-2"></label>
            <label>Gender ID<input x-model="bulkCallModal.genderId" class="mt-1 block w-full rounded border px-2 py-2"></label><label>Nationality ID<input x-model="bulkCallModal.nationalityId" class="mt-1 block w-full rounded border px-2 py-2"></label>
          </div>
          <label class="flex items-center gap-2 font-semibold"><input type="checkbox" x-model="bulkCallModal.createEvent"> Create Event for eligible calls (no events or Open status)</label>
          <label>Event Name<select x-model="bulkCallModal.eventName" :disabled="!bulkCallModal.createEvent" class="mt-1 block w-full rounded border px-2 py-2"><option value="">Select event name</option><template x-for="item in eventNameOptions" :key="item.id"><option :value="item.id" x-text="item.name"></option></template></select></label>
          <label>Event Outcome<select x-model="bulkCallModal.outcomeId" :disabled="!bulkCallModal.createEvent" class="mt-1 block w-full rounded border px-2 py-2"><option value="">Select outcome</option><template x-for="item in eventOutcomeOptions" :key="item.id"><option :value="item.id" x-text="item.name"></option></template></select></label>
        </div>
        <p class="mt-3 text-xs" :class="bulkCallModal.error ? 'text-red-700' : 'text-gray-700'" x-text="bulkCallModal.error || bulkCallModal.summary"></p>
        <div class="mt-4 flex justify-end gap-2 border-t pt-3"><button type="button" @click="bulkCallModal.open=false" :disabled="bulkCallModal.running" class="rounded border px-3 py-2 text-xs">Cancel</button><button type="button" @click="submitBulkCallUpdate()" :disabled="bulkCallModal.running" class="rounded bg-blue-700 px-4 py-2 text-xs font-semibold text-white" x-text="bulkCallModal.running ? 'Processing…' : 'Apply Bulk Update'"></button></div>
      </div>
    </div>

    <section x-show="mainTab==='calls'" x-cloak class="rounded-lg border border-gray-200 bg-white p-5">
    <div class="flex flex-wrap items-start justify-between gap-3">
      <div><h3 class="text-lg font-semibold text-gray-900">Calls</h3><p class="mt-1 text-sm text-gray-500">Live call-log inventory follows V6 status × branch pagination. CSV export remains available below.</p></div>
      <button type="button" @click="generateCallsReport()" :disabled="loading" class="rounded-md bg-emerald-700 px-4 py-2 text-sm font-semibold text-white hover:bg-emerald-800 disabled:cursor-not-allowed disabled:opacity-50" x-text="loading ? 'Generating…' : 'Generate Calls Report'"></button>
    </div>
    <div x-show="error" x-text="error" role="alert" class="mt-4 rounded-md border border-red-200 bg-red-50 p-3 text-sm text-red-700"></div>
    <div x-show="callsReportFiles.length" class="mt-4 rounded-md border border-emerald-200 bg-emerald-50 p-3">
      <p class="text-sm font-semibold text-emerald-900" x-text="callsReportFiles.length + ' report file(s) ready'"></p>
      <div class="mt-2 divide-y divide-emerald-100"><template x-for="file in callsReportFiles" :key="file"><div class="flex flex-wrap items-center justify-between gap-3 py-2"><span class="break-all text-xs text-emerald-800" x-text="file"></span><a :href="'/api/crm/calls/download?file=' + encodeURIComponent(file)" :download="file" class="rounded-md border border-emerald-700 px-3 py-2 text-sm font-semibold text-emerald-800 hover:bg-emerald-100">Download CSV</a></div></template></div>
    </div>
    <p class="mt-4 text-xs text-gray-500">Calls continues to use the original <code>task/download-call-log-data</code> signed-URL and CSV download pipeline. It is not represented as a paginated JSON table.</p>
  </section>
  <section x-show="mainTab==='apilog'" x-cloak class="rounded-lg border border-gray-200 bg-white p-5">
    <h3 class="text-lg font-semibold text-gray-900">API Log</h3>
    <p class="mt-1 text-sm text-gray-500">Request and response diagnostics for CRM Manager, CRM, Webex, and WxCC.</p>
    <div class="mt-4 flex flex-wrap items-center justify-between gap-2"><p class="text-sm text-gray-500">Recent Runner and application HTTP exchanges. Sensitive fields are redacted in diagnostic files.</p><div class="flex flex-wrap items-center gap-2"><input type="search" x-model="apiLogFilter" placeholder="Filter API log" class="w-48 rounded border border-gray-300 px-3 py-2 text-sm"><select x-model="apiLogMethodFilter" class="rounded border border-gray-300 px-3 py-2 text-sm"><option value="">All methods</option><option value="GET">GET</option><option value="POST">POST</option><option value="PUT">PUT</option><option value="PATCH">PATCH</option><option value="DELETE">DELETE</option></select><label class="flex items-center gap-1 text-xs"><input type="checkbox" x-model="apiLogOnlyErrors"> Errors only</label><button type="button" @click="exportApiLogCsv()" class="rounded bg-slate-100 px-3 py-2 text-sm">Export CSV</button><button type="button" @click="resetTableState('apilog')" class="rounded bg-slate-100 px-3 py-2 text-sm">Reset Filters & Sort</button><button type="button" @click="loadTab('apilog', true)" class="rounded bg-slate-100 px-3 py-2 text-sm">Refresh</button></div></div>
    <pre class="mt-3 max-h-96 overflow-auto rounded bg-gray-950 p-3 text-xs text-gray-100" x-text="filteredApiLogText || 'No matching API events.'"></pre>
  </section>

  <div x-show="mainTab==='users'" x-cloak>
  <div class="rounded-lg border border-gray-200 bg-white p-4">
    <div class="mb-4 flex flex-wrap gap-2 border-b border-gray-200" role="tablist" aria-label="User categories">
      <button type="button" role="tab" @click="selectTab('crm')" :aria-selected="activeTab==='crm'" :class="activeTab==='crm' ? 'border-b-2 border-emerald-600 text-emerald-700' : 'text-gray-500'" class="px-4 py-2 text-sm font-semibold">CRM Users & Agents</button>
      <button type="button" role="tab" @click="selectTab('webex')" :aria-selected="activeTab==='webex'" :class="activeTab==='webex' ? 'border-b-2 border-emerald-600 text-emerald-700' : 'text-gray-500'" class="px-4 py-2 text-sm font-semibold">WxCC Users & Agents</button>
    </div>
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div>
        <h3 class="font-semibold text-gray-900" x-text="tabTitle"></h3>
        <p class="mt-1 text-xs text-gray-500" x-show="activeTab==='crm'">Manage CRM users and agent profiles. All changes are sent through the authenticated CRM process.</p>
      </div>
      <div class="flex w-full max-w-xl flex-wrap gap-2"><input type="search" x-model="filters[activeTab]" placeholder="Filter by name or email" class="min-w-0 flex-1 rounded-md border border-gray-300 px-3 py-2 text-sm focus:border-emerald-500 focus:outline-none"><button type="button" x-show="activeTab==='crm'" @click="openCrmCreateUser()" class="rounded-md bg-emerald-700 px-3 py-2 text-xs font-semibold text-white">Create User (CRM + Webex)</button><button type="button" x-show="activeTab==='webex'" @click="openCreate()" class="rounded-md bg-blue-600 px-3 py-2 text-xs font-semibold text-white">Create Webex User</button></div>
    </div>
    <div class="mt-3 grid grid-cols-1 gap-2 sm:grid-cols-3 lg:grid-cols-4">
      <label class="text-xs text-gray-600">User status<select x-model="userStatusFilter" class="mt-1 block w-full rounded border px-2 py-2 text-sm"><option value="">All statuses</option><option value="active">Active</option><option value="disabled">Disabled</option></select></label>
      <label x-show="activeTab==='webex'" class="text-xs text-gray-600">Site<select x-model="userSiteFilter" class="mt-1 block w-full rounded border px-2 py-2 text-sm"><option value="">All sites</option><template x-for="site in wxccSites" :key="site.id"><option :value="site.id" x-text="site.name || site.siteName || site.id"></option></template></select></label>
      <label x-show="activeTab==='webex'" class="text-xs text-gray-600">Team<select x-model="userTeamFilter" class="mt-1 block w-full rounded border px-2 py-2 text-sm"><option value="">All teams</option><template x-for="team in wxccTeams" :key="team.id"><option :value="team.id" x-text="team.name || team.teamName || team.id"></option></template></select></label>
      <label x-show="activeTab==='webex'" class="text-xs text-gray-600">Role<select x-model="userRoleFilter" class="mt-1 block w-full rounded border px-2 py-2 text-sm"><option value="">All roles</option><option value="agent">Agent</option><option value="supervisor">Supervisor</option></select></label>
      <label x-show="activeTab==='webex'" class="text-xs text-gray-600">Desktop / Agent profile<select x-model="userDesktopProfileFilter" class="mt-1 block w-full rounded border px-2 py-2 text-sm"><option value="">All profiles</option><template x-for="profile in wxccAgentProfiles" :key="profile.id"><option :value="profile.id" x-text="profile.name || profile.profileName || profile.id"></option></template></select></label>
      <label x-show="activeTab==='webex'" class="text-xs text-gray-600">Skill profile<select x-model="userSkillProfileFilter" class="mt-1 block w-full rounded border px-2 py-2 text-sm"><option value="">All skill profiles</option><template x-for="profile in wxccSkillProfiles" :key="profile.id"><option :value="profile.id" x-text="profile.name || profile.profileName || profile.id"></option></template></select></label>
      <label x-show="activeTab==='webex'" class="text-xs text-gray-600">Contact Center enabled<select x-model="userContactCenterFilter" class="mt-1 block w-full rounded border px-2 py-2 text-sm"><option value="">All</option><option value="true">Enabled</option><option value="false">Disabled</option></select></label>
    </div>
    <div x-show="activeTab==='crm'" class="mt-3 grid grid-cols-1 gap-2 sm:grid-cols-3 lg:grid-cols-4">
      <label class="text-xs text-gray-600">Agent profile / status<select x-model="userAgentStatusFilter" class="mt-1 block w-full rounded border px-2 py-2 text-sm"><option value="">All agent profiles</option><option value="has_profile">Has profile</option><option value="no_profile">No profile</option><option value="agent_active">Agent active</option><option value="agent_inactive">Agent inactive</option></select></label>
      <label class="text-xs text-gray-600">User type / role<select x-model="userTypeFilter" class="mt-1 block w-full rounded border px-2 py-2 text-sm"><option value="">All types</option><template x-for="type in crmUserTypes" :key="type"><option :value="type" x-text="type"></option></template></select></label>
      <label class="text-xs text-gray-600">CRM access group<select x-model="userAccessGroupFilter" class="mt-1 block w-full rounded border px-2 py-2 text-sm"><option value="">All access groups</option><template x-for="group in crmAccessGroups" :key="group.id"><option :value="group.id" x-text="group.name"></option></template></select></label>
      <label class="text-xs text-gray-600">Branch<select @focus="ensureMasterMenus()" x-model="userBranchFilter" class="mt-1 block w-full rounded border px-2 py-2 text-sm"><option value="">All branches</option><template x-for="branch in masterMenus.branches" :key="branch.id"><option :value="branch.id" x-text="branch.name"></option></template></select></label>
      <label class="text-xs text-gray-600">Team<select @focus="ensureMasterMenus()" x-model="userTeamFilter" class="mt-1 block w-full rounded border px-2 py-2 text-sm"><option value="">All teams</option><template x-for="team in masterMenus.teams" :key="team.id"><option :value="team.id" x-text="team.name"></option></template></select></label>
      <label class="text-xs text-gray-600">Updated date range<div class="mt-1 flex gap-1"><input aria-label="Updated from" type="date" x-model="userUpdatedFrom" class="min-w-0 w-1/2 rounded border px-2 py-2 text-sm"><input aria-label="Updated to" type="date" x-model="userUpdatedTo" class="min-w-0 w-1/2 rounded border px-2 py-2 text-sm"></div></label>
    </div>

    <div x-show="selectedUserIds.length > 0" class="mt-4 flex flex-wrap items-center justify-between gap-3 rounded-md border border-emerald-200 bg-emerald-50 p-3">
      <span class="text-sm font-medium text-emerald-900" x-text="selectedUserIds.length + ' users selected'"></span>
      <div class="flex flex-wrap gap-2">
        <button type="button" x-show="activeTab==='webex'" @click="openBulkEdit()" class="rounded-md bg-emerald-700 px-3 py-2 text-xs font-semibold text-white">Bulk Update</button><button type="button" x-show="activeTab==='crm'" @click="openCrmBulkUpdate()" class="rounded-md bg-emerald-700 px-3 py-2 text-xs font-semibold text-white">Bulk Update CRM</button>
        <button type="button" x-show="activeTab==='webex'" @click="bulkSetWebexStatus(true)" class="rounded-md border border-emerald-700 px-3 py-2 text-xs font-semibold text-emerald-800">Bulk Activate</button>
        <button type="button" x-show="activeTab==='webex'" @click="bulkSetWebexStatus(false)" class="rounded-md border border-emerald-700 px-3 py-2 text-xs font-semibold text-emerald-800">Bulk Deactivate</button>
        <button type="button" @click="selectedUserIds=[]" class="rounded-md border border-gray-300 bg-white px-3 py-2 text-xs">Clear Selection</button>
      </div>
    </div>
    <div class="mt-4 flex flex-wrap items-center justify-between gap-2">
      <div class="flex flex-wrap gap-2">
        <button type="button" @click="exportRowsCsv(visibleUsers, activeTab + '-users.csv')" class="rounded border px-3 py-2 text-xs">Export CSV</button>
        <button type="button" @click="resetTableState('users')" class="rounded border px-3 py-2 text-xs">Reset Filters & Sort</button>
        <button type="button" @click="loadTab(activeTab, true)" :disabled="loading" class="rounded border px-3 py-2 text-xs disabled:opacity-50">Refresh</button>
      </div>
      <span class="text-xs text-gray-500" x-text="visibleUsers.length + ' users'"></span>
    </div>
    <div class="mt-2 overflow-x-auto">
      <table class="min-w-full divide-y divide-gray-200 text-sm">
        <thead class="bg-gray-50 text-left text-xs uppercase tracking-wide text-gray-500">
          <tr>
            <th class="px-3 py-3"><input type="checkbox" @change="toggleAllVisible($event.target.checked)" :checked="visibleUsers.length>0 && visibleUsers.every(user => selectedUserIds.includes(activeTab==='crm' ? crmUserId(user) : (user.id || user.userId)))" aria-label="Select all visible users"></th>
            <th class="px-3 py-3"><button type="button" @click="toggleSort('users','name')">Name <span x-text="sortLabel('users','name')"></span></button></th><th class="px-3 py-3"><button type="button" @click="toggleSort('users','email')">Email <span x-text="sortLabel('users','email')"></span></button></th><th class="px-3 py-3" x-show="activeTab==='crm'"><button type="button" @click="toggleSort('users','status')">User Status <span x-text="sortLabel('users','status')"></span></button></th><th class="px-3 py-3" x-show="activeTab==='crm'"><button type="button" @click="toggleSort('users','agent_status')">Agent Profile <span x-text="sortLabel('users','agent_status')"></span></button></th><th class="px-3 py-3" x-show="activeTab==='crm'"><button type="button" @click="toggleSort('users','branch')">Branch <span x-text="sortLabel('users','branch')"></span></button></th><th class="px-3 py-3" x-show="activeTab==='crm'"><button type="button" @click="toggleSort('users','team')">Team <span x-text="sortLabel('users','team')"></span></button></th><th class="px-3 py-3" x-show="activeTab==='crm'"><button type="button" @click="toggleSort('users','created')">Created <span x-text="sortLabel('users','created')"></span></button></th><th class="px-3 py-3" x-show="activeTab==='crm'"><button type="button" @click="toggleSort('users','updated')">Updated <span x-text="sortLabel('users','updated')"></span></button></th><th class="px-3 py-3" x-show="activeTab==='webex'"><button type="button" @click="toggleSort('users','agent_status')">Agent Status <span x-text="sortLabel('users','agent_status')"></span></button></th><th class="px-3 py-3" x-show="activeTab==='webex'"><button type="button" @click="toggleSort('users','site')">Site <span x-text="sortLabel('users','site')"></span></button></th><th class="px-3 py-3" x-show="activeTab==='webex'"><button type="button" @click="toggleSort('users','team')">Team <span x-text="sortLabel('users','team')"></span></button></th><th class="px-3 py-3" x-show="activeTab==='webex'"><button type="button" @click="toggleSort('users','contact_center')">Contact Center <span x-text="sortLabel('users','contact_center')"></span></button></th><th class="sticky right-0 bg-gray-50 px-3 py-3" x-show="activeTab==='webex' || activeTab==='crm'">Actions</th>
          </tr>
        </thead>
        <tbody class="divide-y divide-gray-100">
          <template x-for="(user,index) in visibleUsers" :key="activeTab==='crm' ? crmUserId(user) : (user.id || user.userId || user.email || index)">
            <tr class="hover:bg-gray-50">
              <td class="px-3 py-3"><input type="checkbox" :value="activeTab==='crm' ? crmUserId(user) : (user.id || user.userId)" x-model="selectedUserIds" :aria-label="'Select ' + userName(user)"></td>
              <td class="whitespace-nowrap px-3 py-3 font-medium text-gray-900" x-text="userName(user)"></td>
              <td class="whitespace-nowrap px-3 py-3 text-gray-600" x-text="userEmail(user)"></td>
              <td class="whitespace-nowrap px-3 py-3 text-gray-600" x-show="activeTab==='crm'" x-text="crmUserStatus(user)"></td>
              <td class="whitespace-nowrap px-3 py-3 text-gray-600" x-show="activeTab==='crm'" x-text="crmAgentStatus(user)"></td>
              <td class="px-3 py-3 text-gray-600" x-show="activeTab==='crm'" x-text="crmBranchNames(user)"></td>
              <td class="px-3 py-3 text-gray-600" x-show="activeTab==='crm'" x-text="crmTeamNames(user)"></td>
              <td class="px-3 py-3 text-gray-600" x-show="activeTab==='crm'" x-text="fmtDate(crmUserRecord(user).created_at)"></td>
              <td class="px-3 py-3 text-gray-600" x-show="activeTab==='crm'" x-text="fmtDate(user.agent_profile?.updated_at || crmUserRecord(user).updated_at)"></td>
              <td class="px-3 py-3 text-gray-600" x-show="activeTab==='webex'" x-text="wxccAgentStatus(user)"></td>
              <td class="px-3 py-3 text-gray-600" x-show="activeTab==='webex'" x-text="user.siteName || user.site?.name || '—'"></td>
              <td class="px-3 py-3 text-gray-600" x-show="activeTab==='webex'" x-text="webexTeamNames(user) || '—'"></td>
              <td class="px-3 py-3 text-gray-600" x-show="activeTab==='webex'" x-text="user.contactCenterEnabled === true ? 'Enabled' : (user.contactCenterEnabled === false ? 'Disabled' : '—')"></td>
              <td class="sticky right-0 whitespace-nowrap bg-white px-3 py-3" x-show="activeTab==='webex' || activeTab==='crm'">
                <template x-if="activeTab==='crm'"><span><button type="button" @click="openUserDetails(user)" class="mr-2 text-blue-700 hover:underline">Details</button><button type="button" @click="openCrmEditUser(user)" class="mr-2 text-emerald-700 hover:underline">Edit</button><button type="button" x-show="user.agent_profile?.id" @click="setCrmAgentOnline(user)" :disabled="operationBusy || user.agent_profile?.active===true" class="mr-2 text-indigo-700 hover:underline disabled:opacity-50">Set Online</button><button type="button" @click="deactivateCrmUser(user)" :disabled="operationBusy" class="text-red-700 hover:underline disabled:opacity-50">Deactivate</button></span></template>
                <template x-if="activeTab==='webex'"><span><button type="button" @click="openUserDetails(user)" class="mr-2 text-blue-700 hover:underline">Details</button><button type="button" @click="openWxccEdit(user)" class="mr-2 text-purple-700 hover:underline">Edit</button><button type="button" @click="setWxccUserActive(user, user.active !== false)" :disabled="operationBusy || operationUnknown" class="mr-2 text-red-700 hover:underline disabled:opacity-50" x-show="user.wxccUserId" x-text="user.active === false ? 'Activate User' : 'Suspend User'"></button><button type="button" @click="setWxccUserStatus(user, user.contactCenterEnabled !== true)" :disabled="operationBusy || operationUnknown" class="text-blue-700 hover:underline disabled:opacity-50" x-text="user.contactCenterEnabled === true ? 'Disable CC' : 'Enable CC'"></button></span></template>
              </td>
            </tr>
          </template>
          <tr x-show="!loading && visibleUsers.length===0"><td colspan="14" class="px-3 py-10 text-center text-gray-500">No matching users. Check backend registration, OAuth scopes, and filters.</td></tr>
        </tbody>
      </table>
    </div>
    <div class="mt-3 text-xs text-gray-500" x-show="loading">Loading inventory…</div>
  </div>





  </div>

  <div x-cloak x-show="detailModal.open" x-transition.opacity class="fixed inset-0 z-[70] flex items-center justify-center bg-gray-900/60 p-4" @click.self="detailModal.open=false">
    <section role="dialog" aria-modal="true" class="max-h-[90vh] w-full max-w-3xl overflow-y-auto rounded-lg bg-white p-5 shadow-xl">
      <div class="flex items-center justify-between border-b pb-3"><h3 class="font-semibold" x-text="detailModal.title"></h3><button type="button" @click="detailModal.open=false" class="text-sm text-gray-500">Close</button></div>
      <p x-show="detailModal.loading" class="py-4 text-sm text-gray-500">Loading details…</p>
      <p x-show="detailModal.error" x-text="detailModal.error" class="py-3 text-sm text-red-700"></p>
      <pre x-show="detailModal.data" class="mt-3 max-h-[65vh] overflow-auto rounded bg-gray-50 p-3 text-xs" x-text="JSON.stringify(detailModal.data, null, 2)"></pre>
    </section>
  </div>

  <div x-cloak x-show="crmUserModal.open" x-transition.opacity class="fixed inset-0 z-[60] flex items-center justify-center bg-gray-900/60 p-4" @click.self="if(!crmUserModal.saving) crmUserModal.open=false">
    <section role="dialog" aria-modal="true" aria-labelledby="crm-user-modal-title" class="max-h-[92vh] w-full max-w-4xl overflow-y-auto rounded-lg bg-white p-6 shadow-xl">
      <div class="flex items-center justify-between border-b pb-3">
        <h3 id="crm-user-modal-title" class="text-lg font-semibold" x-text="crmUserModal.mode==='create' ? 'Create CRM + Webex User' : 'Edit CRM User'"></h3>
        <button type="button" @click="crmUserModal.open=false" :disabled="crmUserModal.saving" class="text-sm text-gray-500">Close</button>
      </div>
      <div x-show="crmUserModal.error" x-text="crmUserModal.error" class="mt-3 rounded border border-red-200 bg-red-50 p-3 text-sm text-red-700"></div>
      <div class="mt-4 grid grid-cols-1 gap-3 md:grid-cols-3">
        <label class="text-xs text-gray-600">First name *<input x-model="crmUserModal.form.first_name" class="mt-1 w-full rounded border px-3 py-2 text-sm" required></label>
        <label class="text-xs text-gray-600">Last name *<input x-model="crmUserModal.form.last_name" class="mt-1 w-full rounded border px-3 py-2 text-sm" required></label>
        <label class="text-xs text-gray-600">Email *<input type="email" x-model="crmUserModal.form.email" class="mt-1 w-full rounded border px-3 py-2 text-sm" required></label>
        <label class="text-xs text-gray-600">Phone *<input x-model="crmUserModal.form.phone" class="mt-1 w-full rounded border px-3 py-2 text-sm" required></label>
        <label class="text-xs text-gray-600">Country code<input x-model="crmUserModal.form.country_code" class="mt-1 w-full rounded border px-3 py-2 text-sm"></label>
        <label class="text-xs text-gray-600">User type<input x-model="crmUserModal.form.type" class="mt-1 w-full rounded border px-3 py-2 text-sm"></label>
        <label class="text-xs text-gray-600">CRM access group *<select x-model="crmUserModal.form.accessGroupId" class="mt-1 w-full rounded border px-3 py-2 text-sm"><option value="">Select access group</option><template x-for="group in crmAccessGroups" :key="group.id"><option :value="group.id" x-text="group.name"></option></template></select></label>
        <label class="text-xs text-gray-600">Cognito username<input x-model="crmUserModal.form.cognito_username" class="mt-1 w-full rounded border px-3 py-2 text-sm"></label>
        <label class="text-xs text-gray-600">Cognito password <span x-show="crmUserModal.mode==='edit'">(leave blank to keep)</span><input type="password" x-model="crmUserModal.form.cognito_password" autocomplete="new-password" class="mt-1 w-full rounded border px-3 py-2 text-sm"></label>
        <label class="text-xs text-gray-600">Agent Priline<input x-model="crmUserModal.form.priline" class="mt-1 w-full rounded border px-3 py-2 text-sm"></label>
        <label class="text-xs text-gray-600 md:col-span-1">Branches<select multiple x-model="crmUserModal.form.branchIds" class="mt-1 min-h-24 w-full rounded border px-2 py-2"><template x-for="branch in masterMenus.branches" :key="branch.id"><option :value="branch.id" x-text="branch.name"></option></template></select></label>
        <label class="text-xs text-gray-600 md:col-span-1">Teams<select multiple x-model="crmUserModal.form.teamIds" class="mt-1 min-h-24 w-full rounded border px-2 py-2"><template x-for="team in masterMenus.teams" :key="team.id"><option :value="team.id" x-text="team.name"></option></template></select></label>
      </div>
      <div x-show="crmUserModal.mode==='create'" class="mt-4 rounded border border-gray-200 p-3">
        <label class="flex items-center gap-2 text-sm font-semibold text-gray-800"><input type="checkbox" x-model="crmUserModal.form.create_webex"> Also create the Webex organization identity</label>
        <div x-show="crmUserModal.form.create_webex" class="mt-3 space-y-3">
          <p class="text-xs text-gray-500">The same name and email will be used in both systems. License identifiers are hidden; usage and unit counts are shown.</p>
          <div><h4 class="mb-2 text-xs font-semibold uppercase tracking-wide text-gray-500">Webex licenses</h4>
            <template x-for="license in standardWebexLicenses" :key="license.id"><label class="flex items-start gap-2 border-b border-gray-100 py-2 text-xs"><input type="checkbox" :value="license.id" x-model="crmUserModal.form.license_ids" class="mt-1"><span><span class="block font-medium text-gray-800" x-text="license.name || license.displayName || 'Unnamed license'"></span><span class="block text-gray-500" x-text="licenseUsageLabel(license)"></span></span></label></template>
          </div>
          <div><h4 class="mb-2 text-xs font-semibold uppercase tracking-wide text-gray-500">Contact Center licenses</h4>
            <template x-for="license in contactCenterLicenses" :key="license.id"><label class="flex items-start gap-2 border-b border-gray-100 py-2 text-xs"><input type="checkbox" :value="license.id" x-model="crmUserModal.form.license_ids" class="mt-1"><span><span class="block font-medium text-gray-800" x-text="license.name || license.displayName || 'Unnamed license'"></span><span class="block text-gray-500" x-text="licenseUsageLabel(license)"></span></span></label></template>
          </div>
        </div>
      </div>
      <ol x-show="crmUserModal.steps.length" class="mt-3 space-y-1 rounded border border-gray-200 bg-gray-50 p-3 text-xs"><template x-for="(step,index) in crmUserModal.steps" :key="index"><li class="flex justify-between gap-3"><span x-text="step.label"></span><span class="font-semibold" x-text="step.status"></span></li></template></ol>
      <div class="mt-4 flex flex-wrap gap-5 text-sm">
        <label class="flex items-center gap-2"><input type="checkbox" x-model="crmUserModal.form.also_create_agent"> Create / maintain Agent Profile</label>
        <label class="flex items-center gap-2" x-show="crmUserModal.mode==='edit'"><input type="checkbox" x-model="crmUserModal.form.agentActive"> Agent active</label>
      </div>
      <div class="mt-5 flex justify-end gap-2 border-t pt-4">
        <button type="button" @click="crmUserModal.open=false" :disabled="crmUserModal.saving" class="rounded border px-4 py-2 text-sm">Cancel</button>
        <button type="button" @click="saveCrmUser()" :disabled="crmUserModal.saving || crmUserModal.completed" class="rounded bg-emerald-700 px-4 py-2 text-sm font-semibold text-white disabled:opacity-50" x-text="crmUserModal.saving ? 'Saving…' : (crmUserModal.completed ? 'Completed' : (crmUserModal.mode==='create' ? 'Create CRM + Webex User' : 'Save Changes'))"></button>
      </div>
    </section>
  </div>

  <div x-cloak x-show="crmBulkModal.open" x-transition.opacity class="fixed inset-0 z-[60] flex items-center justify-center bg-gray-900/60 p-4" @click.self="if(!crmBulkModal.running) crmBulkModal.open=false">
    <section role="dialog" aria-modal="true" aria-labelledby="crm-bulk-title" class="max-h-[92vh] w-full max-w-3xl overflow-y-auto rounded-lg bg-white p-6 shadow-xl">
      <div class="flex items-center justify-between border-b pb-3"><h3 id="crm-bulk-title" class="text-lg font-semibold">Bulk Update CRM Users</h3><button type="button" @click="crmBulkModal.open=false" :disabled="crmBulkModal.running" class="text-sm text-gray-500">Close</button></div>
      <p class="mt-2 text-xs text-gray-500" x-text="crmBulkModal.summary"></p>
      <div x-show="crmBulkModal.error" x-text="crmBulkModal.error" class="mt-3 rounded border border-red-200 bg-red-50 p-3 text-sm text-red-700"></div>
      <div class="mt-4 grid grid-cols-1 gap-4 sm:grid-cols-2">
        <div class="space-y-2 rounded border p-3">
          <label class="flex items-center gap-2 text-sm"><input type="checkbox" x-model="crmBulkModal.applyUserStatus"> Update user status</label>
          <select x-model="crmBulkModal.userStatus" :disabled="!crmBulkModal.applyUserStatus" class="w-full rounded border px-2 py-2 text-sm"><option value="active">Active</option><option value="inactive">Inactive</option></select>
          <label class="flex items-center gap-2 text-sm"><input type="checkbox" x-model="crmBulkModal.applyAgentStatus"> Update agent profile status</label>
          <select x-model="crmBulkModal.agentStatus" :disabled="!crmBulkModal.applyAgentStatus" class="w-full rounded border px-2 py-2 text-sm"><option :value="true">Active / Online</option><option :value="false">Inactive / Offline</option></select>
          <label class="flex items-center gap-2 text-sm"><input type="checkbox" x-model="crmBulkModal.removeCognito"> Remove Cognito username/password</label>
          <label class="flex items-center gap-2 text-sm"><input type="checkbox" x-model="crmBulkModal.syncEmailIdentity"> Sync agent identity with CRM email</label>
          <label class="flex items-center gap-2 text-sm"><input type="checkbox" x-model="crmBulkModal.applyAccessGroup"> Change CRM access group</label>
          <select x-model="crmBulkModal.accessGroupId" :disabled="!crmBulkModal.applyAccessGroup" class="w-full rounded border px-2 py-2 text-sm"><option value="">Select access group</option><template x-for="group in crmAccessGroups" :key="group.id"><option :value="group.id" x-text="group.name"></option></template></select>
        </div>
        <div class="space-y-3 rounded border p-3">
          <label class="flex items-center gap-2 text-sm"><input type="checkbox" x-model="crmBulkModal.applyBranches"> Update branches</label>
          <select x-model="crmBulkModal.branchMode" :disabled="!crmBulkModal.applyBranches" class="w-full rounded border px-2 py-2 text-sm"><option value="replace">Replace existing</option><option value="append">Append to existing</option></select>
          <select multiple x-model="crmBulkModal.branchIds" :disabled="!crmBulkModal.applyBranches" class="min-h-24 w-full rounded border px-2 py-2 text-sm"><template x-for="branch in masterMenus.branches" :key="branch.id"><option :value="branch.id" x-text="branch.name"></option></template></select>
          <label class="flex items-center gap-2 text-sm"><input type="checkbox" x-model="crmBulkModal.applyTeams"> Update teams</label>
          <select x-model="crmBulkModal.teamMode" :disabled="!crmBulkModal.applyTeams" class="w-full rounded border px-2 py-2 text-sm"><option value="replace">Replace existing</option><option value="append">Append to existing</option></select>
          <select multiple x-model="crmBulkModal.teamIds" :disabled="!crmBulkModal.applyTeams" class="min-h-24 w-full rounded border px-2 py-2 text-sm"><template x-for="team in masterMenus.teams" :key="team.id"><option :value="team.id" x-text="team.name"></option></template></select>
        </div>
      </div>
      <div class="mt-5 flex justify-end gap-2 border-t pt-4"><button type="button" @click="crmBulkModal.open=false" :disabled="crmBulkModal.running" class="rounded border px-4 py-2 text-sm">Cancel</button><button type="button" @click="applyCrmBulkUpdate()" :disabled="crmBulkModal.running" class="rounded bg-emerald-700 px-4 py-2 text-sm font-semibold text-white disabled:opacity-50" x-text="crmBulkModal.running ? 'Updating…' : 'Apply to Selected Users'"></button></div>
    </section>
  </div>

  <div x-cloak x-show="bulkEditOpen" x-transition.opacity class="fixed inset-0 z-50 flex items-center justify-center bg-gray-900/50 p-4" @click.self="bulkEditOpen=false">
    <section role="dialog" aria-modal="true" aria-labelledby="bulk-edit-title" class="w-full max-w-2xl max-h-[90vh] overflow-y-auto rounded-lg bg-white p-6 shadow-xl">
      <div class="flex items-center justify-between">
        <h3 id="bulk-edit-title" class="text-lg font-semibold text-gray-900">Bulk Update <span x-text="bulkTargetTab==='webex'?'Webex Users':'WxCC Users'"></span></h3>
        <button type="button" @click="bulkEditOpen=false" class="text-gray-500 hover:text-gray-900">Close</button>
      </div>
      <p class="mt-1 text-xs text-gray-500">Only checked fields are sent. Each user is updated independently; uncertain outcomes are marked and never retried automatically.</p>
      <div x-show="operationError" x-text="operationError" role="alert" class="mt-3 rounded border border-red-200 bg-red-50 p-3 text-sm text-red-700"></div>
      <div x-show="bulkTargetTab==='webex'" class="mt-4 space-y-3">
        <label class="flex items-center gap-2 text-sm"><input type="checkbox" x-model="bulkForm.apply_first_name"> First name <input x-model.trim="bulkForm.first_name" class="ml-auto w-2/3 rounded border border-gray-300 px-2 py-1"></label>
        <label class="flex items-center gap-2 text-sm"><input type="checkbox" x-model="bulkForm.apply_last_name"> Last name <input x-model.trim="bulkForm.last_name" class="ml-auto w-2/3 rounded border border-gray-300 px-2 py-1"></label>
        <label class="flex items-center gap-2 text-sm"><input type="checkbox" x-model="bulkForm.apply_display_name"> Display name <input x-model.trim="bulkForm.display_name" class="ml-auto w-2/3 rounded border border-gray-300 px-2 py-1"></label>
        <label class="flex items-center gap-2 text-sm"><input type="checkbox" x-model="bulkForm.apply_title"> Title <input x-model.trim="bulkForm.title" class="ml-auto w-2/3 rounded border border-gray-300 px-2 py-1"></label>
      </div>
      <div x-show="bulkTargetTab==='wxcc'" class="mt-4 space-y-3">
        <label class="flex items-center gap-2 text-sm"><input type="checkbox" x-model="bulkForm.apply_site_id"> Site
          <select x-model="bulkForm.site_id" class="ml-auto w-2/3 rounded border border-gray-300 px-2 py-1"><option value="">Select site</option><template x-for="site in wxccSites" :key="site.id"><option :value="site.id" x-text="site.name || site.id"></option></template></select>
        </label>
        <label class="flex items-center gap-2 text-sm"><input type="checkbox" x-model="bulkForm.apply_skill_profile_id"> Skill Profile
          <select x-model="bulkForm.skill_profile_id" class="ml-auto w-2/3 rounded border border-gray-300 px-2 py-1"><option value="">Select profile</option><template x-for="profile in wxccSkillProfiles" :key="profile.id"><option :value="profile.id" x-text="profile.name || profile.id"></option></template></select>
        </label>
        <label class="flex items-center gap-2 text-sm"><input type="checkbox" x-model="bulkForm.apply_agent_profile_id"> Desktop Profile
          <select x-model="bulkForm.agent_profile_id" class="ml-auto w-2/3 rounded border border-gray-300 px-2 py-1"><option value="">Select profile</option><template x-for="profile in wxccAgentProfiles" :key="profile.id"><option :value="profile.id" x-text="profile.name || profile.id"></option></template></select>
        </label>
        <label class="flex items-center gap-2 text-sm"><input type="checkbox" x-model="bulkForm.apply_multimedia_profile_id"> Multimedia Profile
          <select x-model="bulkForm.multimedia_profile_id" class="ml-auto w-2/3 rounded border border-gray-300 px-2 py-1"><option value="">Select profile</option><template x-for="profile in wxccMultimediaProfiles" :key="profile.id"><option :value="profile.id" x-text="profile.name || profile.id"></option></template></select>
        </label>
        <label class="block text-sm">Teams
          <div class="mt-1 flex items-center gap-2"><input type="checkbox" x-model="bulkForm.apply_team_ids"> Replace selected users' team assignments</div>
          <select multiple x-model="bulkForm.team_ids" class="mt-1 min-h-24 w-full rounded border border-gray-300 px-2 py-1"><template x-for="team in wxccTeams" :key="team.id"><option :value="team.id" x-text="team.name || team.id"></option></template></select>
        </label>
        <div class="grid grid-cols-1 gap-2 sm:grid-cols-3">
          <label class="flex items-center gap-2 text-sm"><input type="checkbox" x-model="bulkForm.apply_contact_center_enabled"> Contact Center</label>
          <label class="flex items-center gap-2 text-sm"><input type="checkbox" x-model="bulkForm.apply_agent_capabilities_enabled"> Agent</label>
          <label class="flex items-center gap-2 text-sm"><input type="checkbox" x-model="bulkForm.apply_supervisor_capabilities_enabled"> Supervisor</label>
        </div>
        <div class="grid grid-cols-1 gap-2 sm:grid-cols-3">
          <label class="text-sm">Contact Center <select x-model="bulkForm.contact_center_enabled" class="mt-1 w-full rounded border border-gray-300 px-2 py-1"><option :value="true">Enabled</option><option :value="false">Disabled</option></select></label>
          <label class="text-sm">Agent <select x-model="bulkForm.agent_capabilities_enabled" class="mt-1 w-full rounded border border-gray-300 px-2 py-1"><option :value="true">Enabled</option><option :value="false">Disabled</option></select></label>
          <label class="text-sm">Supervisor <select x-model="bulkForm.supervisor_capabilities_enabled" class="mt-1 w-full rounded border border-gray-300 px-2 py-1"><option :value="true">Enabled</option><option :value="false">Disabled</option></select></label>
        </div>
      </div>
      <div x-show="bulkResults.length" class="mt-4 max-h-48 overflow-y-auto rounded border border-gray-200 p-3">
        <template x-for="(result,index) in bulkResults" :key="index">
          <div class="flex justify-between gap-3 border-b border-gray-100 py-1 text-xs last:border-0"><span x-text="result.user_id"></span><span :class="result.status==='success'?'text-emerald-700':(result.status==='unknown'?'text-amber-700':'text-red-700')" x-text="result.status + (result.message ? ': '+result.message : '')"></span></div>
        </template>
      </div>
      <div class="mt-4 flex justify-end gap-2">
        <button type="button" @click="bulkEditOpen=false" class="rounded-md border border-gray-300 px-4 py-2 text-sm">Close</button>
        <button type="button" @click="runBulkUpdate()" :disabled="operationBusy || selectedUserIds.length===0" class="rounded-md bg-emerald-600 px-4 py-2 text-sm font-semibold text-white disabled:opacity-50" x-text="operationBusy?'Updating…':'Apply to Selected'"></button>
      </div>
    </section>
  </div>

  <div x-cloak x-show="wxccEditOpen" x-transition.opacity class="fixed inset-0 z-50 flex items-center justify-center bg-gray-900/50 p-4" @click.self="wxccEditOpen=false">
    <section role="dialog" aria-modal="true" aria-labelledby="wxcc-edit-title" class="w-full max-w-2xl rounded-lg bg-white p-6 shadow-xl">
      <div class="flex items-center justify-between">
        <h3 id="wxcc-edit-title" class="text-lg font-semibold text-gray-900">WxCC Agent Assignments</h3>
        <button type="button" @click="wxccEditOpen=false" class="text-gray-500 hover:text-gray-900">Close</button>
      </div>
      <p class="mt-2 text-xs text-gray-500">The full user record is loaded before update. Existing values are preserved unless a selected field is changed.</p>
      <div x-show="wxccEditLoading" class="mt-4 text-sm text-gray-500">Loading user details…</div>
      <div x-show="operationError" x-text="operationError" role="alert" class="mt-3 rounded border border-red-200 bg-red-50 p-3 text-sm text-red-700"></div>
      <form class="mt-4 space-y-4" @submit.prevent="saveWxccUser()" x-show="!wxccEditLoading">
        <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <label class="block text-sm font-medium text-gray-700">Site
            <select x-model="wxccEditForm.site_id" class="mt-1 w-full rounded-md border border-gray-300 px-3 py-2">
              <option value="">Select site</option>
              <template x-for="site in wxccSites" :key="site.id"><option :value="site.id" x-text="site.name || site.id"></option></template>
            </select>
          </label>
          <label class="block text-sm font-medium text-gray-700">Skill Profile
            <select x-model="wxccEditForm.skill_profile_id" class="mt-1 w-full rounded-md border border-gray-300 px-3 py-2">
              <option value="">Select skill profile</option>
              <template x-for="profile in wxccSkillProfiles" :key="profile.id"><option :value="profile.id" x-text="profile.name || profile.id"></option></template>
            </select>
          </label>
          <label class="block text-sm font-medium text-gray-700">Desktop / Agent Profile
            <select x-model="wxccEditForm.agent_profile_id" class="mt-1 w-full rounded-md border border-gray-300 px-3 py-2">
              <option value="">Select desktop profile</option>
              <template x-for="profile in wxccAgentProfiles" :key="profile.id"><option :value="profile.id" x-text="profile.name || profile.id"></option></template>
            </select>
          </label>
          <label class="block text-sm font-medium text-gray-700">Multimedia Profile
            <select x-model="wxccEditForm.multimedia_profile_id" class="mt-1 w-full rounded-md border border-gray-300 px-3 py-2">
              <option value="">Select multimedia profile</option>
              <template x-for="profile in wxccMultimediaProfiles" :key="profile.id"><option :value="profile.id" x-text="profile.name || profile.id"></option></template>
            </select>
          </label>
        </div>
        <label class="block text-sm font-medium text-gray-700">Teams
          <select multiple x-model="wxccEditForm.team_ids" class="mt-1 min-h-28 w-full rounded-md border border-gray-300 px-3 py-2">
            <template x-for="team in wxccTeams" :key="team.id"><option :value="team.id" x-text="team.name || team.id"></option></template>
          </select>
          <span class="mt-1 block text-xs text-gray-500">Use Ctrl / Shift to select multiple teams.</span>
        </label>
        <div class="grid grid-cols-1 gap-3 sm:grid-cols-3">
          <label class="flex items-center gap-2 text-sm text-gray-700"><input type="checkbox" x-model="wxccEditForm.contact_center_enabled"> Contact Center enabled</label>
          <label class="flex items-center gap-2 text-sm text-gray-700"><input type="checkbox" x-model="wxccEditForm.agent_capabilities_enabled"> Agent capabilities</label>
          <label class="flex items-center gap-2 text-sm text-gray-700"><input type="checkbox" x-model="wxccEditForm.supervisor_capabilities_enabled"> Supervisor capabilities</label>
        </div>
        <div class="flex justify-end gap-2">
          <button type="button" @click="wxccEditOpen=false" class="rounded-md border border-gray-300 px-4 py-2 text-sm">Cancel</button>
          <button type="submit" :disabled="operationBusy || operationUnknown || wxccEditLoading" class="rounded-md bg-emerald-600 px-4 py-2 text-sm font-semibold text-white disabled:opacity-50" x-text="operationBusy ? 'Saving…' : 'Save Assignments'"></button>
        </div>
      </form>
    </section>
  </div>

  <div x-cloak x-show="licenseOpen" x-transition.opacity class="fixed inset-0 z-50 flex items-center justify-center bg-gray-900/50 p-4" @click.self="licenseOpen=false">
    <section role="dialog" aria-modal="true" aria-labelledby="webex-license-title" class="w-full max-w-xl rounded-lg bg-white p-6 shadow-xl">
      <div class="flex items-center justify-between">
        <h3 id="webex-license-title" class="text-lg font-semibold text-gray-900">Assign Webex Licenses</h3>
        <button type="button" @click="licenseOpen=false" class="text-gray-500 hover:text-gray-900">Close</button>
      </div>
      <p class="mt-2 text-sm text-gray-600">User: <span class="font-medium" x-text="licenseUserEmail"></span></p>
      <p class="mt-1 text-xs text-gray-500">Licenses are grouped by product family. Usage shows consumed and total units; license identifiers are hidden.</p>
      <div x-show="operationError" x-text="operationError" role="alert" class="mt-3 rounded border border-red-200 bg-red-50 p-3 text-sm text-red-700"></div>
      <pre x-show="licenseResultText" x-text="licenseResultText" class="mt-3 max-h-36 overflow-auto rounded bg-gray-50 p-2 text-xs text-gray-700"></pre>
      <div class="mt-4 max-h-72 space-y-2 overflow-y-auto rounded border border-gray-200 p-3">
        <div class="space-y-3">
          <div><h4 class="mb-2 text-xs font-semibold uppercase tracking-wide text-gray-500">Webex licenses</h4>
            <template x-for="license in standardWebexLicenses" :key="license.id"><label class="flex items-start gap-3 border-b border-gray-100 py-2 text-sm"><input type="checkbox" :value="license.id" x-model="selectedLicenseIds" class="mt-1"><span><span class="block font-medium text-gray-800" x-text="license.name || license.displayName || 'Unnamed license'"></span><span class="block text-xs text-gray-500" x-text="licenseUsageLabel(license)"></span></span></label></template>
          </div>
          <div><h4 class="mb-2 text-xs font-semibold uppercase tracking-wide text-gray-500">Contact Center licenses</h4>
            <template x-for="license in contactCenterLicenses" :key="license.id"><label class="flex items-start gap-3 border-b border-gray-100 py-2 text-sm"><input type="checkbox" :value="license.id" x-model="selectedLicenseIds" class="mt-1"><span><span class="block font-medium text-gray-800" x-text="license.name || license.displayName || 'Unnamed license'"></span><span class="block text-xs text-gray-500" x-text="licenseUsageLabel(license)"></span></span></label></template>
          </div>
        </div>
        <p x-show="webexLicenses.length===0" class="text-sm text-gray-500">No licenses found. Confirm licenses_read authorization.</p>
      </div>
      <div class="mt-4 flex justify-end gap-2">
        <button type="button" @click="licenseOpen=false" class="rounded-md border border-gray-300 px-4 py-2 text-sm">Cancel</button>
        <button type="button" @click="assignWebexLicenses()" :disabled="operationBusy || operationUnknown || selectedLicenseIds.length===0" class="rounded-md bg-emerald-600 px-4 py-2 text-sm font-semibold text-white disabled:opacity-50" x-text="operationBusy ? 'Assigning…' : 'Assign Selected'"></button>
      </div>
    </section>
  </div>


  <div x-cloak x-show="createOpen" x-transition.opacity class="fixed inset-0 z-50 flex items-center justify-center bg-gray-900/50 p-4" @click.self="createOpen=false">
    <section role="dialog" aria-modal="true" aria-labelledby="create-webex-title" class="w-full max-w-2xl max-h-[90vh] overflow-y-auto rounded-lg bg-white p-6 shadow-xl">
      <div class="flex items-center justify-between">
        <h3 id="create-webex-title" class="text-lg font-semibold text-gray-900">Create Webex Organization User</h3>
        <button type="button" @click="createOpen=false" class="text-gray-500 hover:text-gray-900">Close</button>
      </div>
      <p class="mt-2 text-sm text-gray-500">Create the identity, optionally assign licenses, then provision its Contact Center agent after the license synchronization completes.</p>
      <div x-show="operationError" x-text="operationError" role="alert" class="mt-3 rounded border border-red-200 bg-red-50 p-3 text-sm text-red-700"></div>
      <ol x-show="operationSteps.length" class="mt-3 space-y-1 rounded border border-gray-200 bg-gray-50 p-3 text-xs">
        <template x-for="(step,index) in operationSteps" :key="index">
          <li class="flex justify-between gap-3"><span x-text="step.label"></span><span class="font-semibold" :class="step.status==='success'?'text-emerald-700':(step.status==='pending'?'text-amber-700':'text-red-700')" x-text="step.status"></span></li>
        </template>
      </ol>
      <pre x-show="licenseResultText" x-text="licenseResultText" class="mt-3 max-h-36 overflow-auto rounded bg-gray-50 p-2 text-xs text-gray-700"></pre>
      <form class="mt-4 space-y-4" @submit.prevent="createWebexUser()">
        <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <label class="block text-sm font-medium text-gray-700">Full name
            <input required x-model.trim="createForm.full_name" class="mt-1 w-full rounded-md border border-gray-300 px-3 py-2">
          </label>
          <label class="block text-sm font-medium text-gray-700">Email
            <input required type="email" x-model.trim="createForm.email" class="mt-1 w-full rounded-md border border-gray-300 px-3 py-2">
          </label>
        </div>
        <div class="rounded border border-gray-200 p-3">
          <label class="flex items-center gap-2 text-sm font-medium text-gray-800">
            <input type="checkbox" x-model="createForm.assign_licenses">
            Assign selected Webex licenses
          </label>
          <div x-show="createForm.assign_licenses || createForm.provision_wxcc" class="mt-3 max-h-40 space-y-2 overflow-y-auto">
            <div>
              <h4 class="mb-2 text-xs font-semibold uppercase tracking-wide text-gray-500">Webex licenses</h4>
              <template x-for="license in standardWebexLicenses" :key="license.id"><label class="flex items-start gap-2 border-b border-gray-100 py-2 text-sm"><input type="checkbox" :value="license.id" x-model="createForm.license_ids" class="mt-1"><span><span class="block font-medium text-gray-800" x-text="license.name || license.displayName || 'Unnamed license'"></span><span class="block text-xs text-gray-500" x-text="licenseUsageLabel(license)"></span></span></label></template>
            </div>
            <div>
              <h4 class="mb-2 text-xs font-semibold uppercase tracking-wide text-gray-500">Contact Center licenses</h4>
              <template x-for="license in contactCenterLicenses" :key="license.id"><label class="flex items-start gap-2 border-b border-gray-100 py-2 text-sm"><input type="checkbox" :value="license.id" x-model="createForm.license_ids" class="mt-1"><span><span class="block font-medium text-gray-800" x-text="license.name || license.displayName || 'Unnamed license'"></span><span class="block text-xs text-gray-500" x-text="licenseUsageLabel(license)"></span></span></label></template>
            </div>
            <p x-show="webexLicenses.length===0" class="text-xs text-gray-500">No licenses available; confirm licenses_read authorization.</p>
          </div>
        </div>
        <div class="rounded border border-gray-200 p-3">
          <label class="flex items-center gap-2 text-sm font-medium text-gray-800">
            <input type="checkbox" x-model="createForm.provision_wxcc" @change="if(createForm.provision_wxcc) createForm.assign_licenses=true">
            Provision as a WxCC Agent after license assignment
          </label>
          <div x-show="createForm.provision_wxcc" class="mt-3 grid grid-cols-1 gap-3 sm:grid-cols-2">
            <label class="block text-sm text-gray-700">Site
              <select x-model="createForm.site_id" class="mt-1 w-full rounded-md border border-gray-300 px-3 py-2"><option value="">Select site</option><template x-for="site in wxccSites" :key="site.id"><option :value="site.id" x-text="site.name || site.id"></option></template></select>
            </label>
            <label class="block text-sm text-gray-700">Skill Profile
              <select x-model="createForm.skill_profile_id" class="mt-1 w-full rounded-md border border-gray-300 px-3 py-2"><option value="">Select skill profile</option><template x-for="profile in wxccSkillProfiles" :key="profile.id"><option :value="profile.id" x-text="profile.name || profile.id"></option></template></select>
            </label>
            <label class="block text-sm text-gray-700">Desktop / Agent Profile
              <select x-model="createForm.agent_profile_id" class="mt-1 w-full rounded-md border border-gray-300 px-3 py-2"><option value="">Select desktop profile</option><template x-for="profile in wxccAgentProfiles" :key="profile.id"><option :value="profile.id" x-text="profile.name || profile.id"></option></template></select>
            </label>
            <label class="block text-sm text-gray-700">Multimedia Profile
              <select x-model="createForm.multimedia_profile_id" class="mt-1 w-full rounded-md border border-gray-300 px-3 py-2"><option value="">Select multimedia profile</option><template x-for="profile in wxccMultimediaProfiles" :key="profile.id"><option :value="profile.id" x-text="profile.name || profile.id"></option></template></select>
            </label>
            <label class="block text-sm text-gray-700 sm:col-span-2">Teams
              <select multiple x-model="createForm.team_ids" class="mt-1 min-h-24 w-full rounded-md border border-gray-300 px-3 py-2"><template x-for="team in wxccTeams" :key="team.id"><option :value="team.id" x-text="team.name || team.id"></option></template></select>
            </label>
          </div>
        </div>
        <div class="flex flex-wrap justify-end gap-2">
          <button type="button" x-show="pendingWxccProvision" @click="checkWxccSync()" :disabled="operationBusy" class="rounded-md border border-amber-300 px-4 py-2 text-sm text-amber-800 disabled:opacity-50">Check WxCC Sync</button>
          <button type="button" @click="createOpen=false" class="rounded-md border border-gray-300 px-4 py-2 text-sm">Cancel</button>
          <button type="submit" :disabled="operationBusy" class="rounded-md bg-emerald-600 px-4 py-2 text-sm font-semibold text-white disabled:opacity-50" x-text="operationBusy ? 'Processing…' : 'Create / Provision'"></button>
        </div>
      </form>
    </section>
  </div>
  <div x-cloak x-show="editOpen" x-transition.opacity class="fixed inset-0 z-50 flex items-center justify-center bg-gray-900/50 p-4" @click.self="editOpen=false">
    <section role="dialog" aria-modal="true" aria-labelledby="edit-webex-title" class="w-full max-w-lg rounded-lg bg-white p-6 shadow-xl">
      <div class="flex items-center justify-between">
        <h3 id="edit-webex-title" class="text-lg font-semibold text-gray-900">Edit Webex User</h3>
        <button type="button" @click="editOpen=false" class="text-gray-500 hover:text-gray-900">Close</button>
      </div>
      <div x-show="operationError" x-text="operationError" role="alert" class="mt-3 rounded border border-red-200 bg-red-50 p-3 text-sm text-red-700"></div>
      <form class="mt-4 space-y-4" @submit.prevent="saveWebexUser()">
        <label class="block text-sm font-medium text-gray-700">First name
          <input required x-model.trim="editForm.first_name" class="mt-1 w-full rounded-md border border-gray-300 px-3 py-2">
        </label>
        <label class="block text-sm font-medium text-gray-700">Last name
          <input x-model.trim="editForm.last_name" class="mt-1 w-full rounded-md border border-gray-300 px-3 py-2">
        </label>
        <label class="block text-sm font-medium text-gray-700">Display name
          <input x-model.trim="editForm.display_name" class="mt-1 w-full rounded-md border border-gray-300 px-3 py-2">
        </label>
        <label class="block text-sm font-medium text-gray-700">Title
          <input x-model.trim="editForm.title" class="mt-1 w-full rounded-md border border-gray-300 px-3 py-2">
        </label>
        <div class="flex justify-end gap-2">
          <button type="button" @click="editOpen=false" class="rounded-md border border-gray-300 px-4 py-2 text-sm">Cancel</button>
          <button type="submit" :disabled="operationBusy || operationUnknown" class="rounded-md bg-emerald-600 px-4 py-2 text-sm font-semibold text-white disabled:opacity-50" x-text="operationBusy ? 'Saving…' : 'Save Changes'"></button>
        </div>
      </form>
    </section>
  </div>

  <div class="rounded-md border border-amber-200 bg-amber-50 p-3 text-sm text-amber-900">
    Webex identity create/edit/status, license assignment, and WxCC agent provisioning are available when the required scopes are authorized. CRM user mutations remain unavailable because the current CRM backend supports inventory only. Partial or uncertain license outcomes require remote verification before retry.
  </div>
</section>
"#;
    layout_full_width("CRM Manager", content)
}
