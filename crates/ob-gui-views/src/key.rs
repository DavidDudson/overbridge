//! The views a pane can read and the `changed` keys that name them.

/// Which PR list: yours, or the ones asked of you.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PrKind {
    /// `prs`: your PRs.
    Prs,
    /// `reviews`: PRs waiting on your review.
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

/// One view the server serves, with the workspace it is about when it has one.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ViewKey {
    /// `sidebar`.
    Sidebar,
    /// `agent/<ws>`.
    Agent(String),
    /// `top/<ws>`.
    Top(String),
    /// `worklist`.
    Worklist,
    /// `prs/<kind>`.
    Prs(PrKind),
    /// `stats`.
    Stats,
    /// `turns/<ws>`.
    Turns(String),
    /// `requests`.
    Requests,
    /// `proposals`.
    Proposals,
    /// `review`.
    Review,
    /// `held/<ws>`: the held findings of a review workspace.
    Held(String),
    /// `diff/<ws>`: the diff of a workspace's repo folders.
    Diff(String),
}

/// A workspace name that is one path segment of letters, digits, `.`, `_` and `-`, so it cannot reach another view
/// or change what the path means (`?`, `#`, `%`, a space).
pub(crate) fn workspace(name: &str) -> Option<String> {
    let plain = !name.is_empty()
        && name != "."
        && name != ".."
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'));

    plain.then(|| name.to_owned())
}

/// `text` without what could redraw or reorder a line: control characters, line and paragraph separators, and the
/// invisible format characters that flip direction or hide text.
pub(crate) fn plain(text: &str) -> String {
    text.chars().filter(|ch| !is_hidden(*ch)).collect()
}

/// Whether `ch` is a control character or an invisible format character.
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
    /// The view an `event: changed` key asks to read again; none for a key this build does not know.
    ///
    /// The server names the PR lists `prlist:<kind>` and `prs:<kind>` and the stats `perf` and `stats`, for the
    /// same view, so the two spellings give equal keys.
    #[must_use]
    pub fn from_changed(key: &str) -> Option<Self> {
        let (head, arg) = match key.split_once(':') {
            Some((head, arg)) => (head, Some(arg)),
            None => (key, None),
        };

        match (head, arg) {
            ("sidebar", None) => Some(Self::Sidebar),
            ("worklist", None) => Some(Self::Worklist),
            ("requests", None) => Some(Self::Requests),
            ("proposals", None) => Some(Self::Proposals),
            ("review", None) => Some(Self::Review),
            ("stats" | "perf", None) => Some(Self::Stats),
            ("prs" | "prlist", Some(kind)) => PrKind::of(kind).map(Self::Prs),
            ("agent", Some(ws)) => workspace(ws).map(Self::Agent),
            ("top", Some(ws)) => workspace(ws).map(Self::Top),
            ("turns", Some(ws)) => workspace(ws).map(Self::Turns),
            ("held", Some(ws)) => workspace(ws).map(Self::Held),
            ("diff", Some(ws)) => workspace(ws).map(Self::Diff),
            _unknown => None,
        }
    }

    /// The path of `GET` that serves this view.
    #[must_use]
    pub fn path(&self) -> String {
        match self {
            Self::Sidebar => "/view/sidebar".to_owned(),
            Self::Agent(ws) => format!("/view/agent/{ws}"),
            Self::Top(ws) => format!("/view/top/{ws}"),
            Self::Worklist => "/view/worklist".to_owned(),
            Self::Prs(kind) => format!("/view/prs/{}", kind.name()),
            Self::Stats => "/view/stats".to_owned(),
            Self::Turns(ws) => format!("/view/turns/{ws}"),
            Self::Requests => "/view/requests".to_owned(),
            Self::Proposals => "/view/proposals".to_owned(),
            Self::Review => "/view/review".to_owned(),
            Self::Held(ws) => format!("/view/held/{ws}"),
            Self::Diff(ws) => format!("/view/diff/{ws}"),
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
    #[case::top("top:w1", Some(ViewKey::Top("w1".to_owned())))]
    #[case::turns("turns:w1", Some(ViewKey::Turns("w1".to_owned())))]
    #[case::agent("agent:w1", Some(ViewKey::Agent("w1".to_owned())))]
    #[case::held("held:w1", Some(ViewKey::Held("w1".to_owned())))]
    #[case::diff("diff:w1", Some(ViewKey::Diff("w1".to_owned())))]
    #[case::diff_ws_with_path("diff:../x", None)]
    #[case::prs_new("prs:reviews", Some(ViewKey::Prs(PrKind::Reviews)))]
    #[case::prs_old("prlist:reviews", Some(ViewKey::Prs(PrKind::Reviews)))]
    #[case::perf("perf", Some(ViewKey::Stats))]
    #[case::stats("stats", Some(ViewKey::Stats))]
    #[case::proposals("proposals", Some(ViewKey::Proposals))]
    #[case::unknown_view("nope", None)]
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
    #[case::top(ViewKey::Top("w1".to_owned()), "/view/top/w1")]
    #[case::prs(ViewKey::Prs(PrKind::Prs), "/view/prs/prs")]
    #[case::stats(ViewKey::Stats, "/view/stats")]
    #[case::proposals(ViewKey::Proposals, "/view/proposals")]
    fn a_view_has_the_path_the_server_serves(#[case] key: ViewKey, #[case] want: &str) {
        assert_eq!(key.path(), want);
    }
}
