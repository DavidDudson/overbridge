//! What the watch reads of a PR and of a repo's default branch.

use std::collections::BTreeSet;
use std::fmt;

use ob_prlist::Bots;
use serde::de::{MapAccess, Visitor};
use serde::ser::SerializeMap as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Most failing checks a message or row names.
pub const MAX_FAILING: usize = 10;

/// A bot login and the ISO time of its newest review or comment, in list order: when two share a time, the first listed
/// wins.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Activity(Vec<(String, String)>);

impl Activity {
    /// The pairs in order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0
            .iter()
            .map(|(login, at)| (login.as_str(), at.as_str()))
    }
}

impl FromIterator<(String, String)> for Activity {
    fn from_iter<Iter: IntoIterator<Item = (String, String)>>(pairs: Iter) -> Self {
        Self(pairs.into_iter().collect())
    }
}

impl Serialize for Activity {
    fn serialize<Ser: Serializer>(&self, serializer: Ser) -> Result<Ser::Ok, Ser::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        self.0
            .iter()
            .try_for_each(|(login, at)| map.serialize_entry(login, at))?;
        map.end()
    }
}

impl<'de> Deserialize<'de> for Activity {
    fn deserialize<De: Deserializer<'de>>(deserializer: De) -> Result<Self, De::Error> {
        struct Pairs;

        impl<'de> Visitor<'de> for Pairs {
            type Value = Activity;

            fn expecting(&self, fmt: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt.write_str("a map of bot login to ISO time")
            }

            fn visit_map<Access: MapAccess<'de>>(
                self,
                mut map: Access,
            ) -> Result<Activity, Access::Error> {
                let pairs = std::iter::from_fn(|| map.next_entry::<String, String>().transpose())
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(Activity(pairs))
            }
        }

        deserializer.deserialize_map(Pairs)
    }
}

/// One PR as the `@prs` list holds it: the fields a trigger, a need or a hold reads. Absent fields are `None`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PrFacts {
    /// `owner/name`.
    pub repo: String,
    /// PR number.
    pub number: u64,
    /// Web address.
    pub url: String,
    /// Title.
    pub title: String,
    /// Head branch.
    pub branch: Option<String>,
    /// Base branch.
    pub base: Option<String>,
    /// Whether it is a draft.
    pub draft: bool,
    /// Whether it merged.
    pub merged: bool,
    /// `MERGEABLE`, `CONFLICTING` or `UNKNOWN`.
    pub mergeable: Option<String>,
    /// GitHub's merge state (`DIRTY`, `BEHIND`, ...).
    pub merge_state: Option<String>,
    /// `success`, `failure`, `pending` or `none`.
    pub ci: Option<String>,
    /// Head commit.
    pub head: Option<String>,
    /// The merged PR this one is still stacked on.
    pub parent_merged: Option<u64>,
    /// When the head was last pushed (ISO).
    pub head_pushed_at: Option<String>,
    /// Last update (ISO).
    pub updated_at: Option<String>,
    /// Newest review or comment time (ISO) by login.
    pub activity: Activity,
    /// Unresolved review threads opened by bots.
    pub bot_threads: Option<u64>,
    /// Unresolved review threads opened by people.
    pub human_threads: Option<u64>,
    /// Review decision.
    pub decision: Option<String>,
    /// Names of the failing checks.
    pub failing: Option<Vec<String>>,
    /// Whether the check list was cut short.
    pub checks_cut: bool,
    /// The files a base merge conflicts in, as the watch measured them; absent when it could not tell.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conflict_files: Option<Vec<String>>,
}

/// What is red on a repo's default branch: its name and the failing checks of its latest run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MainBreak {
    /// The default branch.
    pub branch: String,
    /// Names of the failing checks.
    pub failing: Vec<String>,
}

/// A check context as the batched read gives it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct CheckContext {
    /// Check run name.
    pub name: Option<String>,
    /// Commit status context.
    pub context: Option<String>,
    /// Check run status.
    pub status: Option<String>,
    /// Check run conclusion.
    pub conclusion: Option<String>,
    /// Commit status state.
    pub state: Option<String>,
}

pub(crate) const FAILED_CONCLUSIONS: [&str; 4] =
    ["FAILURE", "TIMED_OUT", "STARTUP_FAILURE", "ACTION_REQUIRED"];
pub(crate) const FAILED_STATES: [&str; 2] = ["FAILURE", "ERROR"];

impl CheckContext {
    fn failed(&self) -> bool {
        self.status.as_ref().map_or_else(
            || FAILED_STATES.contains(&self.state.as_deref().unwrap_or("")),
            |status| {
                status == "COMPLETED"
                    && FAILED_CONCLUSIONS.contains(&self.conclusion.as_deref().unwrap_or(""))
            },
        )
    }
}

pub(crate) fn advisory_failed(bots: Bots, contexts: &[CheckContext]) -> bool {
    contexts
        .iter()
        .filter(|check| check.failed())
        .filter_map(|check| check.name.as_ref().or(check.context.as_ref()))
        .any(|name| bots.is_advisory(name))
}

/// The sorted names of the failed checks in `contexts`: a completed check run that failed, or a commit status in error.
#[must_use]
pub fn failing_checks(bots: Bots, contexts: &[CheckContext]) -> Vec<String> {
    contexts
        .iter()
        .filter(|check| check.failed())
        .filter_map(|check| check.name.as_ref().or(check.context.as_ref()))
        .filter(|name| !name.is_empty() && !bots.is_advisory(name))
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .take(MAX_FAILING)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit_bots::BOTS;
    use pretty_assertions::assert_eq;

    fn run(name: &str, status: &str, conclusion: &str) -> CheckContext {
        CheckContext {
            name: Some(name.into()),
            status: Some(status.into()),
            conclusion: Some(conclusion.into()),
            ..CheckContext::default()
        }
    }

    fn status(context: &str, state: &str) -> CheckContext {
        CheckContext {
            context: Some(context.into()),
            state: Some(state.into()),
            ..CheckContext::default()
        }
    }

    #[test]
    fn names_failed_runs_and_statuses_sorted_and_unique() {
        let contexts = [
            run("test", "COMPLETED", "FAILURE"),
            run("lint", "COMPLETED", "TIMED_OUT"),
            run("build", "COMPLETED", "SUCCESS"),
            run("slow", "IN_PROGRESS", "FAILURE"),
            run("test", "COMPLETED", "ACTION_REQUIRED"),
            status("ci/deploy", "ERROR"),
            status("ci/ok", "SUCCESS"),
        ];
        assert_eq!(
            failing_checks(BOTS, &contexts),
            ["ci/deploy", "lint", "test"]
        );
    }

    #[test]
    fn keeps_the_first_ten_names() {
        let contexts: Vec<_> = (0..14)
            .map(|index| run(&format!("c{index:02}"), "COMPLETED", "FAILURE"))
            .collect();
        let names = failing_checks(BOTS, &contexts);
        assert_eq!(names.len(), MAX_FAILING);
        assert_eq!(names.last().map(String::as_str), Some("c09"));
    }
}
