//! Autonomous scheduled agent tasks (ai-agent spec). A task runs with no live
//! user, authorized by its stored owner and tenant.

use crate::error::{DomainError, DomainResult};
use crate::ids::{AgentTaskRunId, DocumentId, ScheduledAgentTaskId, TenantId, UserId, WorkspaceId};
use crate::pyvalue::str_repr;
use chrono::{DateTime, Datelike, Duration, DurationRound, Utc};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledAgentTask {
    pub id: ScheduledAgentTaskId,
    pub tenant_id: TenantId,
    pub owner_id: UserId,
    pub name: String,
    pub instruction: String,
    pub workspace_id: WorkspaceId,
    pub schedule_cron: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub document_id: Option<DocumentId>,
    pub enabled: bool,
    pub next_run_at: Option<DateTime<Utc>>,
    pub running: bool,
    pub lease_until: Option<DateTime<Utc>>,
    pub max_tool_rounds: i32,
    pub max_wall_seconds: i32,
    pub max_actions: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentTaskRun {
    pub id: AgentTaskRunId,
    pub tenant_id: TenantId,
    pub task_id: ScheduledAgentTaskId,
    pub owner_id: UserId,
    pub trigger: String,
    pub outcome: String,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub document_id: Option<DocumentId>,
    pub detail: String,
    pub tools_used: Vec<String>,
}

struct Schedule {
    minutes: BTreeSet<u32>,
    hours: BTreeSet<u32>,
    days: BTreeSet<u32>,
    months: BTreeSet<u32>,
    /// 0 is Sunday.
    weekdays: BTreeSet<u32>,
}

impl Schedule {
    fn parse(expression: &str) -> DomainResult<Self> {
        let parts: Vec<&str> = expression.split_whitespace().collect();
        let [minute, hour, day, month, weekday] = parts[..] else {
            return Err(DomainError::validation(
                "cron must have 5 fields: min hour dom mon dow",
            ));
        };
        Ok(Self {
            minutes: field_values(minute, 0, 59)?,
            hours: field_values(hour, 0, 23)?,
            days: field_values(day, 1, 31)?,
            months: field_values(month, 1, 12)?,
            weekdays: field_values(weekday, 0, 6)?,
        })
    }

    fn runs_on(&self, date: chrono::NaiveDate) -> bool {
        self.months.contains(&date.month())
            && self.days.contains(&date.day())
            && self
                .weekdays
                .contains(&date.weekday().num_days_from_sunday())
    }
}

fn field_values(field: &str, low: u32, high: u32) -> DomainResult<BTreeSet<u32>> {
    let mut values = BTreeSet::new();
    for part in field.split(',') {
        let invalid = |what: &str| DomainError::validation(format!("{what}: {}", str_repr(part)));
        let number = |text: &str| {
            text.parse::<u32>()
                .map_err(|_| invalid("invalid cron field"))
        };
        let (range, step) = match part.split_once('/') {
            Some((range, step)) => (range, number(step)?),
            None => (part, 1),
        };
        if step == 0 {
            return Err(invalid("invalid cron step"));
        }
        let (start, end) = match range.split_once('-') {
            _ if range == "*" => (low, high),
            Some((start, end)) => (number(start)?, number(end)?),
            None => (number(range)?, number(range)?),
        };
        if start < low || end > high || start > end {
            return Err(invalid("cron field out of range"));
        }
        values.extend((start..=end).step_by(step as usize));
    }
    Ok(values)
}

/// Accepts a 5-field cron expression with `*`, lists, ranges and steps.
pub fn validate_cron(expression: &str) -> DomainResult<()> {
    Schedule::parse(expression).map(|_| ())
}

/// The first matching minute strictly after `after`, within a year. Day of month
/// and day of week must both match.
pub fn next_cron_time(expression: &str, after: DateTime<Utc>) -> DomainResult<DateTime<Utc>> {
    let schedule = Schedule::parse(expression)?;
    let none = || DomainError::validation("cron expression has no run within a year");
    let minute = Duration::minutes(1);
    let first = (after + minute)
        .duration_trunc(minute)
        .map_err(|_| none())?;
    let end = first + Duration::days(366);
    first
        .date_naive()
        .iter_days()
        .take(367)
        .filter(|date| schedule.runs_on(*date))
        .flat_map(|date| {
            let schedule = &schedule;
            let hours = schedule.hours.iter();
            hours.flat_map(move |hour| {
                schedule
                    .minutes
                    .iter()
                    .filter_map(move |minute| date.and_hms_opt(*hour, *minute, 0))
            })
        })
        .map(|time| time.and_utc())
        .find(|time| *time >= first && *time < end)
        .ok_or_else(none)
}
