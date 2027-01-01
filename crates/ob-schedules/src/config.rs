//! The `schedules:` section. Only the root `config.yml` sets it, since a schedule starts agents by itself.

use std::collections::BTreeMap;

use jiff::tz::TimeZone;
use ob_section::{Reload, Scope, Section};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Cron;

/// One scheduled task. A layer may set only some fields, so completeness is checked on the merged section.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Schedule {
    /// When it runs: minute, hour, day of month, month and weekday, as in crontab.
    pub cron: String,
    /// The registered repo it runs in.
    pub repo: String,
    /// What the run is asked to do.
    pub task: String,
}

/// The `schedules:` section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct SchedulesSection {
    /// The IANA time zone every cron expression is read in.
    pub time_zone: String,
    /// The schedules by name. None by default.
    pub jobs: BTreeMap<String, Schedule>,
}

impl Default for SchedulesSection {
    fn default() -> Self {
        Self {
            time_zone: "UTC".to_owned(),
            jobs: BTreeMap::new(),
        }
    }
}

impl Section for SchedulesSection {
    const NAME: &'static str = "schedules";
    const RELOAD: Reload = Reload::Hot;
    const SCOPE: Scope = Scope::Root;
}

impl SchedulesSection {
    /// The zone the expressions are read in; none when the name is unknown.
    #[must_use]
    pub fn zone(&self) -> Option<TimeZone> {
        TimeZone::get(&self.time_zone).ok()
    }

    /// What `config check` reports, each line starting with its config path.
    #[must_use]
    pub fn problems(&self, registered: impl Fn(&str) -> bool) -> Vec<String> {
        let zone = self.zone().is_none().then(|| {
            format!(
                "schedules.time-zone: unknown time zone `{}`",
                self.time_zone
            )
        });
        let jobs = self
            .jobs
            .keys()
            .flat_map(|name| self.job_problems(name, &registered));

        zone.into_iter().chain(jobs).collect()
    }

    /// The problems of the schedule `name` alone.
    #[must_use]
    pub fn job_problems(&self, name: &str, registered: impl Fn(&str) -> bool) -> Vec<String> {
        let Some(job) = self.jobs.get(name) else {
            return Vec::new();
        };
        let path = format!("schedules.jobs.{name}");
        let cron = job
            .cron
            .parse::<Cron>()
            .err()
            .map(|why| format!("{path}.cron: {why}"));
        let repo = if job.repo.is_empty() {
            Some(format!("{path}.repo: is empty"))
        } else {
            (!registered(&job.repo))
                .then(|| format!("{path}.repo: `{}` is not in repos.toml", job.repo))
        };
        let task = job
            .task
            .trim()
            .is_empty()
            .then(|| format!("{path}.task: is empty"));

        [cron, repo, task].into_iter().flatten().collect()
    }

    /// The section of the root config: `read` is its text, parsed with the caller's YAML parser. No file declares
    /// nothing; none when the file cannot be read or parsed, which is not the same as declaring nothing.
    #[must_use]
    pub fn of_root(
        read: std::io::Result<String>,
        parse: impl FnOnce(&str) -> Option<Value>,
    ) -> Option<Self> {
        match read {
            Ok(text) => parse(&text).and_then(|top| Self::load(&top).ok()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Some(Self::default()),
            Err(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    #[test]
    fn nothing_is_scheduled_by_default() {
        let section = SchedulesSection::load(&json!({})).unwrap();

        assert_eq!((section.time_zone.as_str(), section.jobs.len()), ("UTC", 0));
    }

    #[test]
    fn a_job_missing_fields_is_reported() {
        let section = SchedulesSection::load(&json!({ "schedules": {
            "jobs": { "part": { "task": "audit" } },
        } }))
        .unwrap();

        assert_eq!(
            section.problems(|_| true),
            [
                "schedules.jobs.part.cron: needs 5 fields (minute hour day month weekday), got 0",
                "schedules.jobs.part.repo: is empty",
            ]
        );
    }

    #[test]
    fn each_bad_value_is_reported_with_its_path() {
        let section = SchedulesSection::load(&json!({ "schedules": {
            "time-zone": "Nowhere/Else",
            "jobs": {
                "good": { "cron": "0 3 * * *", "repo": "app", "task": "audit" },
                "bad": { "cron": "0 25 * * *", "repo": "gone", "task": " " },
            },
        } }))
        .unwrap();

        assert_eq!(
            section.problems(|repo| repo == "app"),
            [
                "schedules.time-zone: unknown time zone `Nowhere/Else`",
                "schedules.jobs.bad.cron: bad hour `25`",
                "schedules.jobs.bad.repo: `gone` is not in repos.toml",
                "schedules.jobs.bad.task: is empty",
            ]
        );
    }
}
