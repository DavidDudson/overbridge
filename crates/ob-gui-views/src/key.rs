use ob_proto::gui::WorklistScope;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PrKind {
    Prs,
    /// PRs waiting on your review.
    Reviews,
}

impl PrKind {
    const fn name(self) -> &'static str {
        match self {
            Self::Prs => "prs",
            Self::Reviews => "reviews",
        }
    }

    fn of(name: &str) -> Option<Self> {
        match name {
            "prs" => Some(Self::Prs),
            "reviews" => Some(Self::Reviews),
            _other => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum PerfWindow {
    Hour,
    #[default]
    Day,
    Week,
    All,
}

impl PerfWindow {
    pub const ALL: [Self; 4] = [Self::Hour, Self::Day, Self::Week, Self::All];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Hour => "1h",
            Self::Day => "24h",
            Self::Week => "7d",
            Self::All => "all",
        }
    }

    pub(crate) const fn next(self) -> Self {
        match self {
            Self::Hour => Self::Day,
            Self::Day => Self::Week,
            Self::Week => Self::All,
            Self::All => Self::Hour,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ViewKey {
    Sidebar,
    Armadas,
    /// The log beside the title bar's bell.
    Milestones,
    Repos,
    /// The workspaces removed lately, read while the screensaver shows.
    Departures,
    /// What each workspace is called, removed ones included.
    Labels,
    /// A repo's read-only checkout of its default branch.
    Checkout(String),
    Apps,
    AppsUsage,
    Components,
    Agent(String),
    Top(String),
    Worklist,
    /// The work list of a scope the user chose.
    WorklistScope(WorklistScope),
    Bindings,
    Prs(PrKind),
    Stats,
    Perf(PerfWindow),
    Checks,
    Turns(String),
    Requests,
    Proposals,
    Review,
    /// Held findings of a review workspace.
    Held(String),
    /// Diff of the workspace's repo folders.
    Diff(String),
    DiffPanel(String),
    CheckViews(String),
    Procs,
    Thread,
    /// One workspace's message-stream session.
    Chat(String),
    /// The artifacts of one workspace, or of every workspace.
    Artifacts(Option<String>),
    /// One artifact with its text, from [`ViewKey::artifact`].
    Artifact(String, String),
    /// A page of the automation log: the filters and cursor as the path writes them, empty for the newest of all.
    Automation(String),
    /// Every setting with where it comes from.
    Settings,
    /// The releases' technical notes.
    Releases,
    /// The removed workspaces.
    Finished,
    FinishedSummary(String),
    FinishedTurns(String),
    /// A workspace and the start of one of its turns.
    FinishedTurn(String, u64),
    /// What a removed workspace changed, a layer each.
    FinishedDiff(String),
    /// One armada's summary, open or closed.
    ArmadaSummary(String),
    /// A workspace's task list, read while an indicator popover shows it.
    Tasks(String),
    /// A workspace's inbox, read while an indicator popover shows it.
    Inbox(String),
    /// A workspace's panel findings, read while the Feedback panel is shown.
    Feedback(String),
    /// A workspace's running and queued checks, read while its header is shown.
    WsChecks(String),
}

/// Only one path segment of letters, digits, `.`, `_` and `-`, so a name cannot reach another view or change what the path
/// means (`?`, `#`, `%`, a space).
pub(crate) fn workspace(name: &str) -> Option<String> {
    let plain = !name.is_empty()
        && name != "."
        && name != ".."
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'));

    plain.then(|| name.to_owned())
}

/// A workspace, or the orchestrator, which writes artifacts too.
fn artifacts_place(name: &str) -> Option<String> {
    if name == "@root" {
        return Some(name.to_owned());
    }

    workspace(name)
}

/// Drops control characters, line and paragraph separators, and invisible format characters that flip direction or hide text.
#[must_use]
pub fn plain(text: &str) -> String {
    text.chars().filter(|ch| !is_hidden(*ch)).collect()
}

pub(crate) const fn is_hidden(ch: char) -> bool {
    ch.is_control()
        || matches!(
            ch,
            '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{2064}'
                | '\u{2066}'..='\u{206f}'
                | '\u{feff}'
        )
}

impl ViewKey {
    /// Whether it reads the workspace picked on the Finished screen.
    #[must_use]
    pub const fn of_a_finished_pick(&self) -> bool {
        matches!(
            self,
            Self::FinishedSummary(_)
                | Self::FinishedTurns(_)
                | Self::FinishedTurn(..)
                | Self::FinishedDiff(_)
        )
    }

    /// None for a key this build does not know. `prlist:<kind>` and `prs:<kind>` name one view. A rebuild publishes `perf` and `stats`; only
    /// `stats` names a view, so it is read once.
    #[must_use]
    pub fn from_changed(key: &str) -> Option<Self> {
        let (head, arg) = match key.split_once(':') {
            Some((head, arg)) => (head, Some(arg)),
            None => (key, None),
        };

        match (head, arg) {
            ("sidebar", None) => Some(Self::Sidebar),
            ("armadas", None) => Some(Self::Armadas),
            ("milestones", None) => Some(Self::Milestones),
            ("departures", None) => Some(Self::Departures),
            ("labels", None) => Some(Self::Labels),
            ("repos", None) => Some(Self::Repos),
            ("checkout", Some(repo)) => workspace(repo).map(Self::Checkout),
            ("apps", None) => Some(Self::Apps),
            ("apps-usage", None) => Some(Self::AppsUsage),
            ("components", None) => Some(Self::Components),
            ("worklist", None) => Some(Self::Worklist),
            ("bindings", None) => Some(Self::Bindings),
            ("requests", None) => Some(Self::Requests),
            ("proposals", None) => Some(Self::Proposals),
            ("review", None) => Some(Self::Review),
            ("procs", None) => Some(Self::Procs),
            ("thread", None) => Some(Self::Thread),
            ("chat", Some(ws)) => workspace(ws).map(Self::Chat),
            ("artifacts", None) => Some(Self::Artifacts(None)),
            ("artifacts", Some(ws)) => artifacts_place(ws).map(|ws| Self::Artifacts(Some(ws))),
            ("stats", None) => Some(Self::Stats),
            ("checks", None) => Some(Self::Checks),
            ("automation", None) => Some(Self::Automation(String::new())),
            ("releases", None) => Some(Self::Releases),
            ("settings", None) => Some(Self::Settings),
            ("finished", None) => Some(Self::Finished),
            ("finished", Some(ws)) => workspace(ws).map(Self::FinishedSummary),
            ("finished-diff", Some(ws)) => workspace(ws).map(Self::FinishedDiff),
            ("prs" | "prlist", Some(kind)) => PrKind::of(kind).map(Self::Prs),
            ("agent", Some("@root")) => Some(Self::Agent("@root".to_owned())),
            ("agent", Some(ws)) => workspace(ws).map(Self::Agent),
            ("top", Some(ws)) => workspace(ws).map(Self::Top),
            ("turns", Some(ws)) => workspace(ws).map(Self::Turns),
            ("held", Some(ws)) => workspace(ws).map(Self::Held),
            ("tasks", Some(ws)) => workspace(ws).map(Self::Tasks),
            ("inbox", Some(ws)) => workspace(ws).map(Self::Inbox),
            ("feedback", Some(ws)) => workspace(ws).map(Self::Feedback),
            ("diff", Some(ws)) => workspace(ws).map(Self::Diff),
            ("diff-panel", Some(ws)) => workspace(ws).map(Self::DiffPanel),
            _unknown => None,
        }
    }

    /// None for a name or id that could reach another view.
    #[must_use]
    pub fn artifact(ws: &str, id: &str) -> Option<Self> {
        Some(Self::Artifact(artifacts_place(ws)?, workspace(id)?))
    }

    #[must_use]
    pub fn path(&self) -> String {
        match self {
            Self::Sidebar => "/view/sidebar".to_owned(),
            Self::Armadas => "/view/armadas".to_owned(),
            Self::Milestones => "/view/milestones".to_owned(),
            Self::Departures => "/view/departures".to_owned(),
            Self::Labels => "/view/labels".to_owned(),
            Self::Repos => "/view/repos".to_owned(),
            Self::Checkout(repo) => format!("/view/checkout/{repo}"),
            Self::Apps => "/view/apps".to_owned(),
            Self::AppsUsage => "/view/apps-usage".to_owned(),
            Self::Components => "/view/components".to_owned(),
            Self::Agent(ws) => format!("/view/agent/{ws}"),
            Self::Top(ws) => format!("/view/top/{ws}"),
            Self::Worklist => "/view/worklist".to_owned(),
            Self::WorklistScope(scope) => format!("/view/worklist?scope={}", scope.as_str()),
            Self::Bindings => "/view/bindings".to_owned(),
            Self::Prs(kind) => format!("/view/prs/{}", kind.name()),
            Self::Stats => "/view/stats".to_owned(),
            Self::Perf(window) => format!("/view/perf/{}", window.name()),
            Self::Checks => "/view/perf/checks".to_owned(),
            Self::Turns(ws) => format!("/view/turns/{ws}"),
            Self::Requests => "/view/requests".to_owned(),
            Self::Proposals => "/view/proposals".to_owned(),
            Self::Review => "/view/review".to_owned(),
            Self::Held(ws) => format!("/view/held/{ws}"),
            Self::Diff(ws) => format!("/view/diff/{ws}"),
            Self::DiffPanel(ws) => format!("/view/diff-panel/{ws}"),
            Self::CheckViews(view) => format!("/view/checks/{view}"),
            Self::Procs => "/view/procs".to_owned(),
            Self::Thread => "/view/thread".to_owned(),
            Self::Chat(ws) => format!("/view/chat/{ws}"),
            Self::Artifacts(None) => "/view/artifacts".to_owned(),
            Self::Artifacts(Some(ws)) => format!("/view/artifacts/{ws}"),
            Self::Artifact(ws, id) => format!("/view/artifacts/{ws}/{id}"),
            Self::Automation(arg) if arg.is_empty() => "/view/automation".to_owned(),
            Self::Automation(arg) => format!("/view/automation/{arg}"),
            Self::Releases => "/view/releases".to_owned(),
            Self::Settings => "/view/settings".to_owned(),
            Self::Finished => "/view/finished".to_owned(),
            Self::FinishedSummary(ws) => format!("/view/finished/{ws}"),
            Self::FinishedTurns(ws) => format!("/view/finished-turns/{ws}"),
            Self::FinishedTurn(ws, at) => format!("/view/finished-turn/{ws}/{at}"),
            Self::FinishedDiff(ws) => format!("/view/finished-diff/{ws}"),
            Self::ArmadaSummary(name) => format!("/view/armadas/{name}"),
            Self::Tasks(ws) => format!("/view/tasks/{ws}"),
            Self::Inbox(ws) => format!("/view/inbox/{ws}"),
            Self::Feedback(ws) => format!("/view/feedback/{ws}"),
            Self::WsChecks(ws) => format!("/view/ws-checks/{ws}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::sidebar("sidebar", Some(ViewKey::Sidebar))]
    #[case::thread("thread", Some(ViewKey::Thread))]
    #[case::chat("chat:w1", Some(ViewKey::Chat("w1".to_owned())))]
    #[case::apps("apps", Some(ViewKey::Apps))]
    #[case::apps_usage("apps-usage", Some(ViewKey::AppsUsage))]
    #[case::top("top:w1", Some(ViewKey::Top("w1".to_owned())))]
    #[case::turns("turns:w1", Some(ViewKey::Turns("w1".to_owned())))]
    #[case::agent("agent:w1", Some(ViewKey::Agent("w1".to_owned())))]
    #[case::orchestrator("agent:@root", Some(ViewKey::Agent("@root".to_owned())))]
    #[case::held("held:w1", Some(ViewKey::Held("w1".to_owned())))]
    #[case::checkout("checkout:web", Some(ViewKey::Checkout("web".to_owned())))]
    #[case::diff("diff:w1", Some(ViewKey::Diff("w1".to_owned())))]
    #[case::diff_panel("diff-panel:w1", Some(ViewKey::DiffPanel("w1".to_owned())))]
    #[case::diff_ws_with_path("diff:../x", None)]
    #[case::prs_new("prs:reviews", Some(ViewKey::Prs(PrKind::Reviews)))]
    #[case::prs_old("prlist:reviews", Some(ViewKey::Prs(PrKind::Reviews)))]
    #[case::perf_rides_with_stats("perf", None)]
    #[case::stats("stats", Some(ViewKey::Stats))]
    #[case::proposals("proposals", Some(ViewKey::Proposals))]
    #[case::procs("procs", Some(ViewKey::Procs))]
    #[case::departures("departures", Some(ViewKey::Departures))]
    #[case::labels("labels", Some(ViewKey::Labels))]
    #[case::automation("automation", Some(ViewKey::Automation(String::new())))]
    #[case::releases("releases", Some(ViewKey::Releases))]
    #[case::settings("settings", Some(ViewKey::Settings))]
    #[case::finished("finished", Some(ViewKey::Finished))]
    #[case::finished_summary("finished:w1", Some(ViewKey::FinishedSummary("w1".to_owned())))]
    #[case::finished_path("finished:../x", None)]
    #[case::unknown_view("nope", None)]
    #[case::artifacts("artifacts", Some(ViewKey::Artifacts(None)))]
    #[case::artifacts_of("artifacts:w1", Some(ViewKey::Artifacts(Some("w1".to_owned()))))]
    #[case::artifacts_path("artifacts:../x", None)]
    #[case::unknown_kind("prs:mine", None)]
    #[case::missing_ws("top:", None)]
    #[case::ws_with_path("top:../requests", None)]
    #[case::ws_with_query("turns:a?b", None)]
    #[case::ws_with_space("turns:a b", None)]
    #[case::extra_arg("worklist:x", None)]
    fn a_changed_key_names_its_view(#[case] key: &str, #[case] want: Option<ViewKey>) {
        assert_eq!(ViewKey::from_changed(key), want);
    }

    #[test]
    fn plain_text_loses_controls_separators_and_direction_marks() {
        assert_eq!(plain("a\u{1b}b\u{202e}c\u{2028}d\u{200b}e"), "abcde");
        assert_eq!(plain("ordinary é 日本"), "ordinary é 日本");
    }

    #[rstest]
    #[case::sidebar(ViewKey::Sidebar, "/view/sidebar")]
    #[case::armadas(ViewKey::Armadas, "/view/armadas")]
    #[case::milestones(ViewKey::Milestones, "/view/milestones")]
    #[case::repos(ViewKey::Repos, "/view/repos")]
    #[case::apps(ViewKey::Apps, "/view/apps")]
    #[case::checkout(ViewKey::Checkout("web".to_owned()), "/view/checkout/web")]
    #[case::apps_usage(ViewKey::AppsUsage, "/view/apps-usage")]
    #[case::top(ViewKey::Top("w1".to_owned()), "/view/top/w1")]
    #[case::prs(ViewKey::Prs(PrKind::Prs), "/view/prs/prs")]
    #[case::stats(ViewKey::Stats, "/view/stats")]
    #[case::proposals(ViewKey::Proposals, "/view/proposals")]
    #[case::procs(ViewKey::Procs, "/view/procs")]
    #[case::departures(ViewKey::Departures, "/view/departures")]
    #[case::labels(ViewKey::Labels, "/view/labels")]
    #[case::automation(ViewKey::Automation("24h~failed~~~".to_owned()), "/view/automation/24h~failed~~~")]
    #[case::releases(ViewKey::Releases, "/view/releases")]
    #[case::finished(ViewKey::Finished, "/view/finished")]
    #[case::finished_summary(ViewKey::FinishedSummary("w1".to_owned()), "/view/finished/w1")]
    #[case::finished_turns(ViewKey::FinishedTurns("w1".to_owned()), "/view/finished-turns/w1")]
    #[case::finished_turn(ViewKey::FinishedTurn("w1".to_owned(), 5), "/view/finished-turn/w1/5")]
    #[case::finished_diff(ViewKey::FinishedDiff("w1".to_owned()), "/view/finished-diff/w1")]
    #[case::armada_summary(ViewKey::ArmadaSummary("night".to_owned()), "/view/armadas/night")]
    #[case::checks(ViewKey::CheckViews("runs/7d".to_owned()), "/view/checks/runs/7d")]
    #[case::tasks(ViewKey::Tasks("w1".to_owned()), "/view/tasks/w1")]
    #[case::inbox(ViewKey::Inbox("w1".to_owned()), "/view/inbox/w1")]
    #[case::ws_checks(ViewKey::WsChecks("w1".to_owned()), "/view/ws-checks/w1")]
    #[case::artifacts(ViewKey::Artifacts(None), "/view/artifacts")]
    #[case::artifact(ViewKey::Artifact("@root".to_owned(), "1a2b".to_owned()), "/view/artifacts/@root/1a2b")]
    fn a_view_has_the_path_the_server_serves(#[case] key: ViewKey, #[case] want: &str) {
        assert_eq!(key.path(), want);
    }
}
