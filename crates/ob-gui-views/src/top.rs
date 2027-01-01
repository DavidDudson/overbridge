//! A workspace's lineage (work item and PRs), buttons and requests, from the server's `Top`.
//!
//! Tracker and PR text is stripped of control characters. Nothing here runs a command: the shell carries out an [`Action`].

use ob_gui_api::{
    Header, HeaderCard, HeaderChecks, HeaderJob, HeaderLayer, HeaderPr, HeaderRepo, HeaderRisk,
    JobState, MainCheck, PrState, Priority, Reviewer,
};
use ob_proto::gui::{
    ButtonSide, PrStatus, StateCard, StatePending, Top, TopButton, TopItem, TopJob, TopJobState,
    TopLink, TopPr,
};

use crate::key::{plain, workspace};
use crate::steps::step_list;

/// From the server classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Merged,
    /// Ready to merge.
    Good,
    /// Failing or conflicting.
    Bad,
    /// Waiting on checks or blocked.
    Warn,
    /// Closed, unknown, or not a PR.
    Muted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Subject {
    Pr,
    Item,
    /// A link with neither.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line<'model> {
    pub subject: Subject,
    pub label: String,
    /// Only an `http` or `https` link, so a tracker cannot make the shell open a file or an app.
    pub url: Option<&'model str>,
    pub tone: Tone,
    /// A PR's status in a word.
    pub state: Option<&'static str>,
    /// Draft, layer, review decision, threads, behind, checks pending.
    pub badges: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ButtonLine<'model> {
    /// `<repo>/<id>`.
    pub key: &'model str,
    /// The `status` command's output, else the id.
    pub text: String,
    /// From the `status` command.
    pub color: Option<&'model str>,
    /// Drawn before the lineage, not after it.
    pub left: bool,
}

/// The shell carries it out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action<'model> {
    Open(&'model str),
    /// Reread the workspace's PRs and buttons.
    Refresh(&'model str),
    /// Button key.
    Press(&'model str),
}

/// Sent on the server socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// `POST` for a refresh.
    pub method: &'static str,
    pub path: String,
}

#[must_use]
pub const fn tone_of(status: PrStatus) -> Tone {
    match status {
        PrStatus::Merged => Tone::Merged,
        PrStatus::Mergeable => Tone::Good,
        PrStatus::Failing | PrStatus::Conflict => Tone::Bad,
        PrStatus::Pending | PrStatus::Blocked => Tone::Warn,
        PrStatus::Closed | PrStatus::Unknown => Tone::Muted,
    }
}

const fn state_word(status: PrStatus) -> &'static str {
    match status {
        PrStatus::Merged => "Merged",
        PrStatus::Mergeable => "Mergeable",
        PrStatus::Failing => "Failing",
        PrStatus::Conflict => "Conflict",
        PrStatus::Pending => "Pending",
        PrStatus::Blocked => "Blocked",
        PrStatus::Closed => "Closed",
        PrStatus::Unknown => "Open",
    }
}

/// Nothing when `text` is empty.
fn around(text: &str, before: &str, after: &str) -> String {
    if text.is_empty() {
        String::new()
    } else {
        format!("{before}{text}{after}")
    }
}

/// Id, then status in brackets and title when known.
fn item_label(item: &TopItem) -> String {
    let id = plain(&item.id);
    let status = around(&plain(&item.status), " (", ")");
    let title = around(&plain(&item.title), ": ", "");

    format!("{id}{status}{title}")
}

fn pr_badges(pr: &TopPr) -> Vec<String> {
    let mut badges = Vec::new();
    if pr.draft {
        badges.push("draft".to_owned());
    }
    if let Some(layer) = pr.layer {
        badges.push(format!("{}/{}", layer.number, layer.of));
    }
    if let Some(decision) = pr.decision.as_deref().filter(|text| !text.is_empty()) {
        badges.push(plain(decision).to_lowercase());
    }
    if let Some(threads) = pr.human_threads.filter(|count| *count > 0) {
        badges.push(format!("{threads} threads"));
    }
    if pr.behind == Some(true) {
        badges.push("behind".to_owned());
    }
    if pr.checks_pending == Some(true) {
        badges.push("checks pending".to_owned());
    }

    badges
}

pub(crate) fn openable(url: &str) -> Option<&str> {
    let web = ["http://", "https://"].iter().any(|scheme| {
        url.get(..scheme.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(scheme))
    });

    (web && !url.chars().any(char::is_whitespace) && plain(url) == url).then_some(url)
}

fn line_of(link: &TopLink) -> Line<'_> {
    let tone = link.status.map_or(Tone::Muted, tone_of);
    let (subject, label, badges) = match (&link.pr, &link.item) {
        (Some(pr), _) => (Subject::Pr, plain(&link.label), pr_badges(pr)),
        (None, Some(item)) => (Subject::Item, item_label(item), Vec::new()),
        (None, None) => (Subject::Other, plain(&link.label), Vec::new()),
    };

    Line {
        subject,
        label,
        url: openable(&link.url),
        tone,
        state: link.pr.as_ref().and(link.status).map(state_word),
        badges,
    }
}

/// In server order.
#[must_use]
pub fn lines(top: &Top) -> Vec<Line<'_>> {
    top.links.iter().map(line_of).collect()
}

const fn pr_state(status: PrStatus) -> PrState {
    match status {
        PrStatus::Merged => PrState::Merged,
        PrStatus::Mergeable => PrState::Mergeable,
        PrStatus::Failing => PrState::Failing,
        PrStatus::Conflict => PrState::Conflict,
        PrStatus::Pending => PrState::Pending,
        PrStatus::Blocked => PrState::Blocked,
        PrStatus::Closed => PrState::Closed,
        PrStatus::Unknown => PrState::Unknown,
    }
}

fn pending_text(pending: &StatePending) -> String {
    let what = pending
        .detail
        .as_deref()
        .filter(|detail| !detail.is_empty())
        .map_or_else(|| pending.kind.replace('-', " "), str::to_owned);
    let what = plain(&what);
    if pending.count > 1 {
        format!("{what} ×{}", pending.count)
    } else {
        what
    }
}

fn header_card(card: &StateCard) -> HeaderCard {
    HeaderCard {
        headline: plain(&card.headline.text),
        chips: card.chips.iter().map(|chip| plain(&chip.text)).collect(),
        progress: card.progress.as_ref().map(|progress| plain(&progress.text)),
        steps: card
            .progress
            .as_ref()
            .and_then(|progress| progress.steps.as_ref())
            .map(step_list),
        pending: card.pending.iter().map(pending_text).collect(),
    }
}

fn header_pr(link: &TopLink, pr: &TopPr) -> HeaderPr {
    HeaderPr {
        number: pr.number,
        title: plain(&pr.title),
        url: openable(&link.url).unwrap_or_default().to_owned(),
        state: link.status.map_or_default(pr_state),
        claimed: pr.claimed != Some(false),
        head: pr.head.clone(),
        draft: pr.draft,
        stack: pr.stack.clone(),
        layer: pr.layer.map(|layer| HeaderLayer {
            number: layer.number,
            of: layer.of,
        }),
        reviewers: pr
            .reviewers
            .iter()
            .flatten()
            .map(|reviewer| Reviewer {
                name: plain(&reviewer.name),
                state: plain(&reviewer.state),
                url: reviewer
                    .url
                    .as_deref()
                    .and_then(openable)
                    .unwrap_or_default()
                    .to_owned(),
            })
            .collect(),
        checks: pr.checks.as_ref().map(|checks| HeaderChecks {
            passed: checks.passed,
            pending: checks.pending,
            failing: checks.failing.iter().map(|name| plain(name)).collect(),
            jobs: checks.jobs.iter().filter_map(header_job).collect(),
        }),
    }
}

/// A default-branch check as a job, cleaned as a PR's job is.
#[must_use]
pub fn main_job(check: &MainCheck) -> HeaderJob {
    let job = HeaderJob::from(check);

    HeaderJob {
        name: plain(&job.name),
        workflow: plain(&job.workflow),
        url: openable(&job.url).unwrap_or_default().to_owned(),
        needs: job.needs.iter().map(|name| plain(name)).collect(),
        ..job
    }
}

/// None for a state this build does not name.
#[must_use]
pub fn header_job(job: &TopJob) -> Option<HeaderJob> {
    let state = match job.state {
        TopJobState::Queued => JobState::Queued,
        TopJobState::Running => JobState::Running,
        TopJobState::Waiting => JobState::Waiting,
        TopJobState::Passed => JobState::Passed,
        TopJobState::Failed => JobState::Failed,
        TopJobState::Skipped => JobState::Skipped,
        TopJobState::Unknown => return None,
    };

    Some(HeaderJob {
        name: plain(&job.name),
        workflow: job.workflow.as_deref().map_or_default(plain),
        state,
        url: job
            .url
            .as_deref()
            .and_then(openable)
            .unwrap_or_default()
            .to_owned(),
        started_at: job.started_at,
        completed_at: job.completed_at,
        needs: job.needs.iter().map(|name| plain(name)).collect(),
        expected_ms: job.expected_ms,
        tail_ms: job.tail_ms,
    })
}

/// Pane header text.
#[must_use]
pub fn header(top: &Top) -> Header {
    let mut repos: Vec<HeaderRepo> = Vec::new();
    for (link, pr) in top
        .links
        .iter()
        .filter_map(|link| link.pr.as_ref().map(|pr| (link, pr)))
    {
        let repo = plain(&pr.repo);
        let found = header_pr(link, pr);
        match repos.iter_mut().find(|entry| entry.repo == repo) {
            Some(entry) => entry.prs.push(found),
            None => repos.push(HeaderRepo {
                repo,
                prs: vec![found],
            }),
        }
    }

    Header {
        item: top.item.as_deref().map(plain),
        title: top.title.as_deref().map(plain),
        priority: top.priority.as_ref().map(|found| Priority {
            name: plain(&found.name),
            icon: plain(&found.icon),
        }),
        repos,
        card: top.state.as_ref().map(header_card),
        risk: top
            .risk
            .iter()
            .map(|row| HeaderRisk {
                key: row.key.clone(),
                label: plain(&row.label),
                value: plain(&row.value),
                overridden: row.overridden,
                next: row.next.clone(),
            })
            .collect(),
    }
}

fn button_line(button: &TopButton) -> ButtonLine<'_> {
    let fallback = button.key.rsplit('/').next().unwrap_or(&button.key);
    let text = button.text.as_deref().filter(|text| !text.is_empty());

    ButtonLine {
        key: &button.key,
        text: plain(text.unwrap_or(fallback)),
        color: button.color.as_deref(),
        left: button.side == Some(ButtonSide::Left),
    }
}

/// In config order.
#[must_use]
pub fn buttons(top: &Top) -> Vec<ButtonLine<'_>> {
    top.buttons.iter().map(button_line).collect()
}

/// None when `ws` is not one workspace name.
#[must_use]
pub fn refresh_request(ws: &str) -> Option<Request> {
    workspace(ws).map(|name| Request {
        method: "POST",
        path: format!("/refresh/top/{name}"),
    })
}

/// A refresh that reruns every button's `status` command and rereads the PRs, cached or not.
#[must_use]
pub fn forced_refresh_request(ws: &str) -> Option<Request> {
    refresh_request(ws).map(|request| Request {
        path: format!("{}?force=1", request.path),
        ..request
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn fixture() -> Top {
        let text = include_str!("../../../proto/fixtures/gui/gui-top.full.json");
        serde_json::from_str(text).expect("fixture parses")
    }

    #[test]
    fn the_recorded_top_gives_an_item_line_and_a_pr_line_with_its_facts() {
        let top = fixture();
        let got: Vec<(Subject, String, Tone, Vec<String>)> = lines(&top)
            .into_iter()
            .map(|line| (line.subject, line.label, line.tone, line.badges))
            .collect();

        assert_eq!(
            got,
            [
                (
                    Subject::Item,
                    "ENG-1 (In Progress): do it".to_owned(),
                    Tone::Muted,
                    vec![]
                ),
                (
                    Subject::Pr,
                    "app#7".to_owned(),
                    Tone::Warn,
                    vec![
                        "1/2".to_owned(),
                        "approved".to_owned(),
                        "1 threads".to_owned(),
                        "behind".to_owned(),
                        "checks pending".to_owned()
                    ]
                ),
            ]
        );
    }

    type Pr<Name> = (u64, bool, Option<(u32, u32)>, Option<(u64, u64)>, Vec<Name>);

    fn shape(top: &Top) -> Vec<(String, Vec<Pr<String>>)> {
        header(top)
            .repos
            .into_iter()
            .map(|repo| {
                let prs = repo.prs.into_iter().map(|pr| {
                    let checks = pr.checks.as_ref();

                    (
                        pr.number,
                        pr.draft,
                        pr.layer.map(|layer| (layer.number, layer.of)),
                        checks.map(|found| (found.passed, found.pending)),
                        checks.map_or_default(|found| found.failing.clone()),
                    )
                });

                (repo.repo, prs.collect())
            })
            .collect()
    }

    #[rstest]
    #[case::no_pr(include_str!("../../../proto/fixtures/gui/gui-top.bare.json"), vec![])]
    #[case::draft(
        include_str!("../../../proto/fixtures/gui/gui-top.draft.json"),
        vec![("app", vec![(7, true, None, None, vec![])])]
    )]
    #[case::failing(
        include_str!("../../../proto/fixtures/gui/gui-top.failing.json"),
        vec![("app", vec![(7, false, None, Some((13, 0)), vec!["lint"])])]
    )]
    #[case::stacked(
        include_str!("../../../proto/fixtures/gui/gui-top.stacked.json"),
        vec![("app", vec![
            (7, false, Some((1, 2)), None, vec![]),
            (8, false, Some((2, 2)), Some((2, 1)), vec![]),
        ])]
    )]
    #[case::repos(
        include_str!("../../../proto/fixtures/gui/gui-top.repos.json"),
        vec![
            ("app", vec![(7, false, None, Some((3, 0)), vec![])]),
            ("lib", vec![(3, false, None, Some((1, 0)), vec!["test", "build"])]),
        ]
    )]
    fn the_header_has_one_entry_per_repo_with_its_prs(
        #[case] text: &str,
        #[case] want: Vec<(&str, Vec<Pr<&str>>)>,
    ) {
        let top: Top = serde_json::from_str(text).expect("fixture parses");
        let want: Vec<(String, Vec<Pr<String>>)> = want
            .into_iter()
            .map(|(repo, prs)| {
                let prs = prs
                    .into_iter()
                    .map(|(number, draft, layer, checks, failing)| {
                        let failing = failing.into_iter().map(str::to_owned).collect();

                        (number, draft, layer, checks, failing)
                    });

                (repo.to_owned(), prs.collect())
            })
            .collect();

        assert_eq!(shape(&top), want);
    }

    #[test]
    fn the_header_carries_the_state_card() {
        let mut top: serde_json::Value = serde_json::from_str(include_str!(
            "../../../proto/fixtures/gui/gui-top.draft.json"
        ))
        .expect("fixture parses");
        top["state"] = serde_json::json!({
            "headline": {"key": "pending.question", "class": "pending", "glyph": "q",
                "color": "yellow", "text": "Waiting on you"},
            "chips": [{"key": "rest.draft", "class": "rest", "glyph": "d",
                "color": "muted", "text": "draft"}],
            "pending": [{"kind": "open-question", "count": 2, "since": 1}],
        });

        let card = header(&serde_json::from_value(top).expect("top parses")).card;

        assert_eq!(
            card,
            Some(HeaderCard {
                headline: "Waiting on you".to_owned(),
                chips: vec!["draft".to_owned()],
                progress: None,
                steps: None,
                pending: vec!["open question ×2".to_owned()],
            })
        );
    }

    #[test]
    fn the_header_names_the_item_and_its_priority_and_keeps_reviewers() {
        let text = include_str!("../../../proto/fixtures/gui/gui-top.draft.json");
        let got = header(&serde_json::from_str(text).expect("fixture parses"));

        assert_eq!(
            (got.item, got.title, got.priority.map(|found| found.name)),
            (
                Some("ENG-1".to_owned()),
                Some("do it".to_owned()),
                Some("high".to_owned())
            )
        );
        assert_eq!(
            got.repos[0].prs[0].reviewers,
            [Reviewer {
                name: "Copilot".to_owned(),
                state: "none".to_owned(),
                url: "https://example.test/app/pull/8".to_owned()
            }]
        );
        assert_eq!(got.repos[0].prs[0].title, "feat: x");
    }

    #[rstest]
    #[case::web("https://example.test/run", "https://example.test/run")]
    #[case::file("file:///etc/hosts", "")]
    #[case::app_scheme("vscode://open", "")]
    fn a_default_branch_job_opens_only_a_web_url(#[case] url: &str, #[case] want: &str) {
        let check = MainCheck {
            name: "test".to_owned(),
            workflow: None,
            result: ob_gui_api::CheckResult::Passed,
            url: Some(url.to_owned()),
            started_at: None,
            completed_at: None,
            needs: Vec::new(),
        };

        assert_eq!(main_job(&check).url, want);
    }

    #[test]
    fn tracker_text_loses_its_control_bytes() {
        let mut top = fixture();
        top.links[0].item = Some(TopItem {
            id: "ENG-1".to_owned(),
            title: "do\u{1b}[31m it".to_owned(),
            status: String::new(),
        });

        assert_eq!(lines(&top)[0].label, "ENG-1: do[31m it");
    }

    #[rstest]
    #[case::text("app/open", Some("open"), "open")]
    #[case::fallback_to_id("app/open", None, "open")]
    #[case::empty_text("app/open", Some(""), "open")]
    fn a_button_shows_its_status_text_or_its_id(
        #[case] key: &str,
        #[case] text: Option<&str>,
        #[case] want: &str,
    ) {
        let mut top = fixture();
        top.buttons = vec![TopButton {
            side: None,
            key: key.to_owned(),
            text: text.map(str::to_owned),
            color: None,
        }];

        assert_eq!(buttons(&top)[0].text, want);
    }

    #[test]
    fn only_a_web_link_is_openable() {
        let mut top = fixture();
        let urls = [
            "https://example.test/a",
            "HTTP://example.test/b",
            "file:///etc/passwd",
            "ssh://host/x",
            "https://example.test/\u{1b}x",
            "https://exa mple.test",
            "",
        ];
        let got: Vec<bool> = urls
            .iter()
            .map(|url| {
                top.links[0].url = (*url).to_owned();
                lines(&top)[0].url.is_some()
            })
            .collect();

        assert_eq!(got, [true, true, false, false, false, false, false]);
    }

    #[test]
    fn a_refresh_names_one_workspace_only() {
        assert_eq!(
            refresh_request("ws1"),
            Some(Request {
                method: "POST",
                path: "/refresh/top/ws1".to_owned()
            })
        );
        assert_eq!(refresh_request("../worklist"), None);
    }
}
