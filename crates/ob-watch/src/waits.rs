//! Waits: the conditions a workspace registers, and when each is met or can no longer be.

use std::collections::BTreeMap;

use ob_gh::GhItem;
use ob_gh::ItemKind;
use ob_ids::{GithubTarget, GithubUrl};
use ob_proto::state::{PrBlocker, State, Wait, WaitKind, Workspace};
use ob_time::parse_utc;
use serde_json::Value;

use crate::blocker::{BlockReads, parse_pr_blocker, seen_of};

/// What the shell shows when a condition cannot be read.
pub const WAIT_FORMS: &str = "pr-merged:<pr>, pr-broken:<pr>, pr-passes:<pr> (owner/name#n or a PR URL), issue-pr:<issue> (has an open PR), issue-merged:<issue> (a PR of it merged), issue-closed:<issue>, main-passes:<repo>, run-done:<repo>/<workflow file such as release.yml>@<branch or tag> (a run of it finishes), cpu-below:<percent>/<window such as 10m>, after:<time such as 30m, 2h or 1d, or an ISO UTC time>";

/// What the watch's last read says of a default branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MainBranch {
    Unread,
    State(String),
}

/// A finished workflow run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinishedRun {
    /// When it last changed, epoch ms.
    pub at: u64,
    pub conclusion: String,
    pub url: String,
}

/// What a read says of one workflow's runs on a branch or tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Runs {
    UnknownRepo,
    NoWorkflow,
    /// Newest first.
    Finished(Vec<FinishedRun>),
}

/// A repo name, a workflow file and a branch or tag.
pub type RunKey = (String, String, String);

/// The run a wait names.
#[must_use]
pub fn run_key(wait: &Wait) -> Option<RunKey> {
    Some((
        wait.repo.clone()?,
        wait.workflow.clone()?,
        wait.branch.clone()?,
    ))
}

/// The finished runs of the repo's own branches in a reply of GitHub's runs list; `None` when it is not one.
///
/// A fork's pull request can run on a branch of the same name, so those do not count.
#[must_use]
pub fn parse_runs(reply: &str) -> Option<Vec<FinishedRun>> {
    let reply: Value = serde_json::from_str(reply).ok()?;
    let text = |run: &Value, key: &str| run.get(key)?.as_str().map(str::to_owned);

    Some(
        reply
            .get("workflow_runs")?
            .as_array()?
            .iter()
            .filter(|run| text(run, "status").as_deref() == Some("completed"))
            .filter(|run| {
                let name = |key| run.pointer(key).and_then(Value::as_str);

                name("/head_repository/full_name")
                    .is_some_and(|head| name("/repository/full_name") == Some(head))
            })
            .filter_map(|run| {
                Some(FinishedRun {
                    at: parse_utc(&text(run, "updated_at")?)?,
                    conclusion: text(run, "conclusion").unwrap_or_else(|| "unknown".to_owned()),
                    url: text(run, "html_url")?,
                })
            })
            .collect(),
    )
}

/// Everything a condition can be judged on.
#[derive(Debug, Clone, Default)]
pub struct WaitReads {
    pub items: BlockReads,
    /// Each registered GitHub repo's default branch; none when the registry could not be read.
    pub main: Option<BTreeMap<String, MainBranch>>,
    /// When the default branches were read, epoch ms.
    pub main_at: u64,
    /// Machine CPU samples, oldest first: epoch ms and percent.
    pub cpu: Vec<(u64, f64)>,
    /// The longest time between two samples before the window starts over.
    pub cpu_gap_ms: u64,
    /// Each workflow read that answered.
    pub runs: BTreeMap<RunKey, Runs>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WaitVerdict {
    Pending,
    /// The read failed or did not ask for it.
    Unread,
    Met(String),
    /// It can no longer be met.
    Gone(String),
}

fn duration_ms(text: &str) -> Option<u64> {
    let (number, unit) = text.split_at_checked(text.len().checked_sub(1)?)?;
    let scale: u64 = match unit {
        "s" => 1_000,
        "m" => 60_000,
        "h" => 3_600_000,
        "d" => 86_400_000,
        _ => return None,
    };

    number
        .parse::<u64>()
        .ok()
        .filter(|count| *count > 0)?
        .checked_mul(scale)
}

/// `owner/name#n` or a GitHub issue URL.
fn issue(target: &str, wait: Wait) -> Option<Wait> {
    let found = if target.contains('#') {
        parse_pr_blocker(target)?
    } else {
        let url = target
            .parse::<GithubUrl>()
            .ok()
            .filter(GithubUrl::ends_at_number)?;
        let GithubTarget::Issue(number) = url.target() else {
            return None;
        };

        PrBlocker {
            slug: url.repo().to_string(),
            pr: u64::from(number),
            extra: ob_proto::Extra::new(),
        }
    };

    Some(Wait {
        slug: Some(found.slug),
        number: Some(found.pr),
        ..wait
    })
}

/// `<repo>/<workflow file or id>@<branch or tag>`.
fn run_done(target: &str, wait: Wait) -> Option<Wait> {
    let (repo, rest) = target.split_once('/')?;
    let (workflow, branch) = rest.split_once('@')?;
    let plain = workflow
        .chars()
        .all(|letter| letter.is_ascii_alphanumeric() || "._-".contains(letter));
    let yaml = std::path::Path::new(workflow)
        .extension()
        .is_some_and(|ext| ext == "yml" || ext == "yaml");
    let named = yaml || workflow.chars().all(|letter| letter.is_ascii_digit());

    (!repo.is_empty() && !workflow.is_empty() && plain && named && !branch.is_empty()).then(|| {
        Wait {
            repo: Some(repo.to_owned()),
            workflow: Some(workflow.to_owned()),
            branch: Some(branch.to_owned()),
            ..wait
        }
    })
}

/// The wait `text` names, registered at `now_ms`.
#[must_use]
pub fn parse_wait(text: &str, now_ms: u64) -> Option<Wait> {
    let (name, target) = text.split_once(':')?;
    let wait = |kind| Wait {
        kind,
        since: ob_time::iso_text(now_ms),
        slug: None,
        number: None,
        at: None,
        repo: None,
        percent: None,
        window: None,
        workflow: None,
        branch: None,
        extra: ob_proto::Extra::new(),
    };
    let pr = |kind| {
        parse_pr_blocker(target).map(|pr| Wait {
            slug: Some(pr.slug),
            number: Some(pr.pr),
            ..wait(kind)
        })
    };

    match name {
        "pr-merged" => pr(WaitKind::PrMerged),
        "pr-broken" => pr(WaitKind::PrBroken),
        "pr-passes" => pr(WaitKind::PrPasses),
        "issue-pr" => issue(target, wait(WaitKind::IssuePr)),
        "issue-merged" => issue(target, wait(WaitKind::IssueMerged)),
        "issue-closed" => issue(target, wait(WaitKind::IssueClosed)),
        "main-passes" => (!target.is_empty()).then(|| Wait {
            repo: Some(target.to_owned()),
            ..wait(WaitKind::MainPasses)
        }),
        "run-done" => run_done(target, wait(WaitKind::RunDone)),
        "cpu-below" => {
            let (percent, window) = target.split_once('/')?;

            Some(Wait {
                percent: Some(
                    percent
                        .parse()
                        .ok()
                        .filter(|limit| (1..=100).contains(limit))?,
                ),
                window: Some(duration_ms(window)?),
                ..wait(WaitKind::CpuBelow)
            })
        }
        "after" => duration_ms(target)
            .and_then(|length| now_ms.checked_add(length))
            .or_else(|| parse_utc(target))
            .map(|at| Wait {
                at: Some(at),
                ..wait(WaitKind::After)
            }),
        _ => None,
    }
}

/// The wait in words.
#[must_use]
pub fn describe_wait(wait: &Wait) -> String {
    let repo = || wait.repo.as_deref().unwrap_or("?");
    let pr = || {
        format!(
            "{}#{}",
            wait.slug.as_deref().unwrap_or("?"),
            wait.number.unwrap_or_default()
        )
    };

    match &wait.kind {
        WaitKind::PrMerged => format!("{} to merge", pr()),
        WaitKind::PrBroken => format!("{} to fail CI or conflict", pr()),
        WaitKind::PrPasses => format!("CI to pass on {}", pr()),
        WaitKind::After => format!(
            "the time {}",
            ob_time::iso_text(wait.at.unwrap_or_default())
        ),
        WaitKind::IssuePr => format!("an open PR for {}", pr()),
        WaitKind::IssueMerged => format!("a PR for {} to merge", pr()),
        WaitKind::IssueClosed => format!("{} to close", pr()),
        WaitKind::MainPasses => format!("the default branch of {} to pass", repo()),
        WaitKind::RunDone => format!(
            "{} to finish on {} of {}",
            wait.workflow.as_deref().unwrap_or("?"),
            wait.branch.as_deref().unwrap_or("?"),
            repo()
        ),
        WaitKind::CpuBelow => format!(
            "CPU to average below {}% for {}m",
            wait.percent.unwrap_or_default(),
            wait.window.unwrap_or_default().div_ceil(60_000)
        ),
        WaitKind::Unrecognized(kind) => format!("{kind} (from a newer build)"),
    }
}

/// The PR or issue a wait names, or the verdict when there is none to judge.
fn item_of<'a>(wait: &Wait, reads: &'a BlockReads) -> Result<(String, &'a GhItem), WaitVerdict> {
    let (Some(slug), Some(number)) = (wait.slug.as_deref(), wait.number) else {
        return Err(WaitVerdict::Unread);
    };
    let name = format!("{slug}#{number}");

    match reads
        .get(&slug.to_lowercase())
        .and_then(|by_number| by_number.get(&number))
    {
        None => Err(WaitVerdict::Unread),
        Some(None) => Err(WaitVerdict::Gone(format!("{name} does not exist"))),
        Some(Some(item)) => Ok((name, item)),
    }
}

fn pr_verdict(wait: &Wait, name: &str, item: &GhItem) -> WaitVerdict {
    if item.kind != ItemKind::Pr {
        return WaitVerdict::Gone(format!("{name} is not a PR"));
    }
    let now = seen_of(item);

    match (&wait.kind, item.state.as_str()) {
        (WaitKind::PrMerged, "MERGED") => WaitVerdict::Met(format!("{name} merged")),
        (_, "MERGED") => WaitVerdict::Gone(format!("{name} merged first")),
        (_, state) if state != "OPEN" => {
            WaitVerdict::Gone(format!("{name} was closed without merging"))
        }
        (WaitKind::PrBroken, _) if now.ci.is_some() => {
            WaitVerdict::Met(format!("CI failed on {name}"))
        }
        (WaitKind::PrBroken, _) if now.conflict.is_some() => {
            WaitVerdict::Met(format!("{name} has a merge conflict"))
        }
        (WaitKind::PrPasses, _) if item.checks.as_deref() == Some("SUCCESS") => {
            WaitVerdict::Met(format!("CI passed on {name}"))
        }
        _ => WaitVerdict::Pending,
    }
}

fn issue_verdict(wait: &Wait, name: &str, item: &GhItem) -> WaitVerdict {
    if item.kind != ItemKind::Issue {
        return WaitVerdict::Gone(format!("{name} is not an issue"));
    }
    let linked = |state: &str| {
        item.closed_by
            .iter()
            .flatten()
            .find(|pr| pr.state == state)
            .map(|pr| pr.number)
    };
    let closed = item.state == "CLOSED";
    let gone = || WaitVerdict::Gone(format!("{name} was closed with no merged PR"));

    match &wait.kind {
        WaitKind::IssueClosed if closed => WaitVerdict::Met(format!("{name} was closed")),
        WaitKind::IssueMerged => match linked("MERGED") {
            Some(pr) => WaitVerdict::Met(format!("PR #{pr} of {name} merged")),
            None if closed => gone(),
            None => WaitVerdict::Pending,
        },
        WaitKind::IssuePr => match linked("OPEN") {
            Some(pr) => WaitVerdict::Met(format!("PR #{pr} is open for {name}")),
            None if closed => WaitVerdict::Gone(format!("{name} was closed with no open PR")),
            None => WaitVerdict::Pending,
        },
        WaitKind::PrMerged
        | WaitKind::PrBroken
        | WaitKind::PrPasses
        | WaitKind::IssueClosed
        | WaitKind::MainPasses
        | WaitKind::After
        | WaitKind::CpuBelow
        | WaitKind::RunDone
        | WaitKind::Unrecognized(_) => WaitVerdict::Pending,
    }
}

/// The average since the window began, once samples cover all of it without a gap.
fn cpu_average(wait: &Wait, reads: &WaitReads, now_ms: u64) -> Option<f64> {
    let start = now_ms.checked_sub(wait.window?)?;
    let since = parse_utc(&wait.since)?;

    if start < since {
        return None;
    }
    let inside: Vec<(u64, f64)> = reads
        .cpu
        .iter()
        .copied()
        .filter(|(at, _)| (start..=now_ms).contains(at))
        .collect();
    let edges = std::iter::once(start)
        .chain(inside.iter().map(|(at, _)| *at))
        .chain(std::iter::once(now_ms));
    let gapless = edges
        .clone()
        .zip(edges.skip(1))
        .all(|(from, to)| to.saturating_sub(from) <= reads.cpu_gap_ms);
    let (count, sum) = inside.iter().fold((0.0, 0.0), |(count, sum), (_, cpu)| {
        (count + 1.0, sum + cpu)
    });

    (gapless && !inside.is_empty()).then(|| sum / count)
}

/// Only a read taken after the wait began counts: an older one may be of the head before a merge.
fn main_verdict(wait: &Wait, reads: &WaitReads) -> WaitVerdict {
    let repo = wait.repo.as_deref().unwrap_or_default();
    let fresh = parse_utc(&wait.since).is_some_and(|since| reads.main_at > since);
    let Some(main) = reads.main.as_ref() else {
        return WaitVerdict::Pending;
    };

    match main.get(repo) {
        None => WaitVerdict::Gone(format!("{repo} is not a registered GitHub repo")),
        Some(MainBranch::State(state)) if state == "passing" && fresh => {
            WaitVerdict::Met(format!("the default branch of {repo} is passing"))
        }
        Some(MainBranch::State(_) | MainBranch::Unread) => WaitVerdict::Pending,
    }
}

/// Met by a run that finished after the wait began; GitHub's times have whole seconds.
fn run_verdict(wait: &Wait, reads: &WaitReads) -> WaitVerdict {
    let Some(key) = run_key(wait) else {
        return WaitVerdict::Unread;
    };
    let (repo, workflow, branch) = &key;

    match reads.runs.get(&key) {
        None => WaitVerdict::Unread,
        Some(Runs::UnknownRepo) => {
            WaitVerdict::Gone(format!("{repo} is not a registered GitHub repo"))
        }
        Some(Runs::NoWorkflow) => WaitVerdict::Gone(format!("{repo} has no workflow {workflow}")),
        Some(Runs::Finished(runs)) => parse_utc(&wait.since)
            .and_then(|since| {
                runs.iter().find(|run| {
                    run.at >= since.saturating_sub(since.checked_rem(1_000).unwrap_or(0))
                })
            })
            .map_or(WaitVerdict::Pending, |run| {
                WaitVerdict::Met(format!(
                    "{workflow} on {branch} of {repo} finished: {} ({})",
                    run.conclusion, run.url
                ))
            }),
    }
}

#[must_use]
pub fn wait_verdict(wait: &Wait, reads: &WaitReads, now_ms: u64) -> WaitVerdict {
    let with_item =
        |judge: fn(&Wait, &str, &GhItem) -> WaitVerdict| match item_of(wait, &reads.items) {
            Ok((name, item)) => judge(wait, &name, item),
            Err(verdict) => verdict,
        };

    match &wait.kind {
        WaitKind::PrMerged | WaitKind::PrBroken | WaitKind::PrPasses => with_item(pr_verdict),
        WaitKind::IssuePr | WaitKind::IssueMerged | WaitKind::IssueClosed => {
            with_item(issue_verdict)
        }
        WaitKind::MainPasses => main_verdict(wait, reads),
        WaitKind::RunDone => run_verdict(wait, reads),
        WaitKind::After => match wait.at {
            Some(at) if now_ms >= at => {
                WaitVerdict::Met(format!("the time {} passed", ob_time::iso_text(at)))
            }
            _ => WaitVerdict::Pending,
        },
        WaitKind::CpuBelow => match (cpu_average(wait, reads, now_ms), wait.percent) {
            (Some(average), Some(limit))
                if average < f64::from(u32::try_from(limit).unwrap_or(0)) =>
            {
                WaitVerdict::Met(format!("{} held: {average:.0}%", describe_wait(wait)))
            }
            _ => WaitVerdict::Pending,
        },
        WaitKind::Unrecognized(_) => WaitVerdict::Pending,
    }
}

/// The one event a workspace's waits end in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitEnd {
    pub ws: String,
    /// Inbox id: one per registration.
    pub id: String,
    pub met: bool,
    pub why: String,
    /// The waits this was judged on.
    pub waits: Vec<Wait>,
}

impl WaitEnd {
    #[must_use]
    pub fn prompt(&self) -> String {
        let lead = if self.met {
            "What you waited for happened"
        } else {
            "What you waited for can no longer happen"
        };

        format!(
            "{lead}: {}. All your waits are cleared. If you still wait on something, register it with the `wait` tool. If not, continue your work.",
            self.why
        )
    }
}

/// The first met wait, else the first that can no longer be met.
fn end_of(ws: &str, waits: &[Wait], reads: &WaitReads, now_ms: u64) -> Option<WaitEnd> {
    let verdicts: Vec<(&Wait, WaitVerdict)> = waits
        .iter()
        .map(|wait| (wait, wait_verdict(wait, reads, now_ms)))
        .collect();
    let met = verdicts.iter().find_map(|(wait, verdict)| match verdict {
        WaitVerdict::Met(why) => Some((*wait, true, why)),
        WaitVerdict::Pending | WaitVerdict::Unread | WaitVerdict::Gone(_) => None,
    });
    let gone = || {
        verdicts.iter().find_map(|(wait, verdict)| match verdict {
            WaitVerdict::Gone(why) => Some((*wait, false, why)),
            WaitVerdict::Pending | WaitVerdict::Unread | WaitVerdict::Met(_) => None,
        })
    };
    let (wait, met, why) = met.or_else(gone)?;

    Some(WaitEnd {
        ws: ws.to_owned(),
        id: format!("wait:{}:{}", wait.since, describe_wait(wait)),
        met,
        why: why.clone(),
        waits: waits.to_vec(),
    })
}

/// Why none of `waits` can be met any more; `Err` when a read failed, so nothing is known.
fn hopeless(waits: &[Wait], reads: &WaitReads, now_ms: u64) -> Result<Option<String>, ()> {
    let verdicts: Vec<WaitVerdict> = waits
        .iter()
        .map(|wait| wait_verdict(wait, reads, now_ms))
        .collect();

    if verdicts.contains(&WaitVerdict::Unread) {
        return Err(());
    }
    let all_gone = verdicts
        .iter()
        .all(|verdict| matches!(verdict, WaitVerdict::Gone(_)));

    Ok(verdicts
        .into_iter()
        .find_map(|verdict| match verdict {
            WaitVerdict::Gone(why) => Some(why),
            WaitVerdict::Pending | WaitVerdict::Unread | WaitVerdict::Met(_) => None,
        })
        .filter(|_| all_gone))
}

/// The workspaces whose stranded mark is out of date: the new reason, or `None` to drop the mark.
pub fn stranding(
    state: &State,
    removing: impl Fn(&Workspace) -> bool,
    reads: &WaitReads,
    now_ms: u64,
) -> Vec<(String, Option<String>)> {
    state
        .workspaces
        .iter()
        .filter(|(_, workspace)| !removing(workspace))
        .filter_map(|(ws, workspace)| {
            let waits = workspace.waits.as_deref()?;
            let why = hopeless(waits, reads, now_ms).ok()?;

            (why.as_deref() != workspace.stranded()).then(|| (ws.clone(), why))
        })
        .collect()
}

/// Workspaces with waits, skipping those being removed.
pub fn waiting(
    state: &State,
    removing: impl Fn(&Workspace) -> bool,
) -> impl Iterator<Item = (&str, &[Wait])> {
    state
        .workspaces
        .iter()
        .filter(move |(_, workspace)| !removing(workspace))
        .filter_map(|(ws, workspace)| Some((ws.as_str(), workspace.waits.as_deref()?)))
}

/// Every workspace whose waits ended.
pub fn wait_ends(
    state: &State,
    removing: impl Fn(&Workspace) -> bool,
    reads: &WaitReads,
    now_ms: u64,
) -> Vec<WaitEnd> {
    waiting(state, removing)
        .filter_map(|(ws, waits)| end_of(ws, waits, reads, now_ms))
        .collect()
}

#[cfg(test)]
mod stranding_tests {
    use std::collections::BTreeMap;

    use ob_proto::state::{State, Workspace};
    use rstest::rstest;
    use serde_json::json;

    use super::{WaitReads, stranding};

    #[rstest]
    #[case::one_still_pending(&[1, 9], false, None)]
    #[case::every_wait_gone(&[1, 2], false, Some("o/r#1 does not exist"))]
    #[case::already_marked(&[1], true, None)]
    #[case::came_back(&[9], true, Some(""))]
    #[case::unread_keeps_the_mark(&[1, 3], true, None)]
    fn a_workspace_is_stranded_only_when_no_wait_can_be_met(
        #[case] numbers: &[u64],
        #[case] marked: bool,
        // the reason the one change sets, or "" where it clears the mark
        #[case] want: Option<&str>,
    ) {
        let waits: Vec<_> = numbers
            .iter()
            .map(|number| {
                let at = if *number == 9 { u64::MAX } else { 0 };
                if *number == 9 {
                    json!({"kind": "after", "since": "x", "at": at})
                } else {
                    json!({"kind": "pr-merged", "since": "x", "slug": "o/r", "number": number})
                }
            })
            .collect();
        let mut record = json!({ "created": "x", "repos": {}, "waits": waits });
        if marked {
            record["stranded"] = json!({"at": "x", "why": "o/r#1 does not exist"});
        }
        let workspace: Workspace = serde_json::from_value(record).expect("a workspace");
        let state = State {
            workspaces: BTreeMap::from([("w".to_owned(), workspace)]),
            ..State::default()
        };
        let reads = WaitReads {
            items: BTreeMap::from([("o/r".to_owned(), BTreeMap::from([(1, None), (2, None)]))]),
            ..WaitReads::default()
        };
        let want: Vec<_> = want
            .map(|why| {
                let why = (!why.is_empty()).then(|| why.to_owned());
                ("w".to_owned(), why)
            })
            .into_iter()
            .collect();

        assert_eq!(stranding(&state, |_| false, &reads, 1), want);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ob_gh::GhItem;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::{
        MainBranch, Runs, WaitReads, WaitVerdict, end_of, parse_runs, parse_wait, run_key,
        wait_verdict,
    };

    fn reads(item: Option<serde_json::Value>) -> WaitReads {
        let item: Option<GhItem> = item.map(|item| serde_json::from_value(item).expect("an item"));

        WaitReads {
            items: BTreeMap::from([("o/r".to_owned(), BTreeMap::from([(5, item)]))]),
            ..WaitReads::default()
        }
    }

    fn pr(state: &str, checks: &str, mergeable: &str) -> serde_json::Value {
        json!({
            "number": 5, "kind": "pr", "repo": "o/r", "labels": [], "complete": true, "title": "", "state": state, "url": "",
            "checks": checks, "mergeable": mergeable, "headSha": "abc"
        })
    }

    fn word(verdict: &WaitVerdict) -> &'static str {
        match verdict {
            WaitVerdict::Pending => "pending",
            WaitVerdict::Unread => "unread",
            WaitVerdict::Met(_) => "met",
            WaitVerdict::Gone(_) => "gone",
        }
    }

    #[rstest]
    #[case::merged("pr-merged", Some(pr("MERGED", "SUCCESS", "UNKNOWN")), "met")]
    #[case::still_open("pr-merged", Some(pr("OPEN", "FAILURE", "CONFLICTING")), "pending")]
    #[case::closed("pr-merged", Some(pr("CLOSED", "SUCCESS", "UNKNOWN")), "gone")]
    #[case::missing("pr-merged", None, "gone")]
    #[case::ci_failed("pr-broken", Some(pr("OPEN", "FAILURE", "MERGEABLE")), "met")]
    #[case::conflict("pr-broken", Some(pr("OPEN", "SUCCESS", "CONFLICTING")), "met")]
    #[case::healthy("pr-broken", Some(pr("OPEN", "PENDING", "MERGEABLE")), "pending")]
    #[case::merged_before_breaking("pr-broken", Some(pr("MERGED", "SUCCESS", "UNKNOWN")), "gone")]
    #[case::passed("pr-passes", Some(pr("OPEN", "SUCCESS", "MERGEABLE")), "met")]
    #[case::running("pr-passes", Some(pr("OPEN", "PENDING", "MERGEABLE")), "pending")]
    fn a_pr_wait_is_judged_on_the_read(
        #[case] kind: &str,
        #[case] item: Option<serde_json::Value>,
        #[case] expected: &str,
    ) {
        let wait = parse_wait(&format!("{kind}:o/r#5"), 0).expect("a wait");

        assert_eq!(word(&wait_verdict(&wait, &reads(item), 0)), expected);
    }

    fn issue(state: &str, linked: &str) -> serde_json::Value {
        let closed_by: Vec<serde_json::Value> = if linked.is_empty() {
            Vec::new()
        } else {
            vec![json!({"number": 9, "state": linked})]
        };

        json!({
            "number": 5, "kind": "issue", "repo": "o/r", "labels": [], "complete": true,
            "title": "", "state": state, "url": "", "closedBy": closed_by
        })
    }

    #[rstest]
    #[case::pr_opened("issue-pr", issue("OPEN", "OPEN"), "met")]
    #[case::no_pr_yet("issue-pr", issue("OPEN", ""), "pending")]
    #[case::closed_without_pr("issue-pr", issue("CLOSED", ""), "gone")]
    #[case::pr_merged("issue-merged", issue("CLOSED", "MERGED"), "met")]
    #[case::pr_still_open("issue-merged", issue("OPEN", "OPEN"), "pending")]
    #[case::closed_unmerged("issue-merged", issue("CLOSED", ""), "gone")]
    #[case::closed("issue-closed", issue("CLOSED", ""), "met")]
    #[case::open("issue-closed", issue("OPEN", ""), "pending")]
    fn an_issue_wait_is_judged_on_its_linked_prs(
        #[case] kind: &str,
        #[case] item: serde_json::Value,
        #[case] expected: &str,
    ) {
        let wait = parse_wait(&format!("{kind}:o/r#5"), 0).expect("a wait");

        assert_eq!(word(&wait_verdict(&wait, &reads(Some(item)), 0)), expected);
    }

    #[rstest]
    #[case::passing("app", MainBranch::State("passing".into()), 1, "met")]
    #[case::read_before_the_wait("app", MainBranch::State("passing".into()), 0, "pending")]
    #[case::failing("app", MainBranch::State("failing".into()), 1, "pending")]
    #[case::unread("app", MainBranch::Unread, 1, "pending")]
    #[case::unregistered("other", MainBranch::Unread, 1, "gone")]
    fn a_default_branch_wait_follows_the_stored_state(
        #[case] repo: &str,
        #[case] branch: MainBranch,
        #[case] read_at: u64,
        #[case] expected: &str,
    ) {
        let wait = parse_wait("main-passes:app", 0).expect("a wait");
        let reads = WaitReads {
            main: Some(BTreeMap::from([(repo.to_owned(), branch)])),
            main_at: read_at,
            ..WaitReads::default()
        };

        assert_eq!(word(&wait_verdict(&wait, &reads, 0)), expected);
    }

    // registered at 0, window 3 minutes, samples a minute apart, at most 90 s between them
    #[rstest]
    #[case::calm(&[(60_000, 10.0), (120_000, 40.0), (180_000, 10.0)], 180_000, "met")]
    #[case::average_too_high(&[(60_000, 90.0), (120_000, 90.0), (180_000, 10.0)], 180_000, "pending")]
    #[case::gap(&[(60_000, 10.0), (180_000, 10.0)], 180_000, "pending")]
    #[case::stale(&[(60_000, 10.0), (120_000, 10.0)], 300_000, "pending")]
    #[case::too_soon(&[(60_000, 10.0), (120_000, 10.0)], 120_000, "pending")]
    fn a_cpu_wait_needs_a_whole_calm_window(
        #[case] cpu: &[(u64, f64)],
        #[case] now: u64,
        #[case] expected: &str,
    ) {
        let wait = parse_wait("cpu-below:50/3m", 0).expect("a wait");
        let reads = WaitReads {
            cpu: cpu.to_vec(),
            cpu_gap_ms: 90_000,
            ..WaitReads::default()
        };

        assert_eq!(word(&wait_verdict(&wait, &reads, now)), expected);
    }

    fn listed(status: &str, at: &str) -> Runs {
        listed_from("o/app", status, at)
    }

    fn listed_from(head: &str, status: &str, at: &str) -> Runs {
        let reply = json!({"workflow_runs": [{
            "status": status, "conclusion": "failure", "updated_at": at, "html_url": "u",
            "head_repository": {"full_name": head}, "repository": {"full_name": "o/app"}
        }]});

        Runs::Finished(parse_runs(&reply.to_string()).expect("a list"))
    }

    // registered at 00:00:10.500
    #[rstest]
    #[case::finished_after(Some(listed("completed", "1970-01-01T00:00:11Z")), "met")]
    #[case::finished_that_second(Some(listed("completed", "1970-01-01T00:00:10Z")), "met")]
    #[case::finished_before(Some(listed("completed", "1970-01-01T00:00:09Z")), "pending")]
    #[case::still_running(Some(listed("in_progress", "1970-01-01T00:00:11Z")), "pending")]
    #[case::from_a_fork(
        Some(listed_from("fork/app", "completed", "1970-01-01T00:00:11Z")),
        "pending"
    )]
    #[case::no_workflow(Some(Runs::NoWorkflow), "gone")]
    #[case::unknown_repo(Some(Runs::UnknownRepo), "gone")]
    #[case::read_failed(None, "unread")]
    fn a_run_wait_needs_a_run_that_finishes_after_it(
        #[case] runs: Option<Runs>,
        #[case] expected: &str,
    ) {
        let wait = parse_wait("run-done:app/release.yml@main", 10_500).expect("a wait");
        let reads = WaitReads {
            runs: run_key(&wait).into_iter().zip(runs).collect(),
            ..WaitReads::default()
        };

        assert_eq!(word(&wait_verdict(&wait, &reads, 0)), expected);
    }

    #[rstest]
    #[case("run-done:app/release.yml@v1.2", Some("v1.2"))]
    #[case("run-done:app/42@feat/x@y", Some("feat/x@y"))]
    #[case("run-done:app/release.yml", None)]
    #[case("run-done:app/release@main", None)]
    #[case("run-done:app/a?b.yml@main", None)]
    #[case("run-done:release.yml@main", None)]
    fn a_run_wait_is_parsed(#[case] text: &str, #[case] branch: Option<&str>) {
        let wait = parse_wait(text, 0);

        assert_eq!(wait.and_then(|wait| wait.branch).as_deref(), branch);
    }

    #[rstest]
    #[case("after:30s", Some(31_000))]
    #[case("after:2h", Some(7_201_000))]
    #[case("after:1970-01-01T00:01:00Z", Some(60_000))]
    #[case("after:0m", None)]
    #[case("after:soon", None)]
    #[case("pr-merged:nope", None)]
    #[case("later:o/r#5", None)]
    fn a_time_wait_is_parsed(#[case] text: &str, #[case] expected: Option<u64>) {
        assert_eq!(parse_wait(text, 1_000).and_then(|wait| wait.at), expected);
    }

    #[test]
    fn the_first_met_wait_wins_over_an_earlier_impossible_one() {
        let waits = [
            parse_wait("pr-passes:o/r#5", 0).expect("a wait"),
            parse_wait("after:1s", 0).expect("a wait"),
        ];
        let end = end_of("w1", &waits, &reads(None), 1_000).expect("an end");

        assert_eq!(
            (end.met, end.why.as_str()),
            (true, "the time 1970-01-01T00:00:01.000Z passed")
        );
    }
}
