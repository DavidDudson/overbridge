//! The top pane: a workspace's lineage (its work item and PRs), its buttons and the requests it can make.
//!
//! The model is the server's `Top`; this turns it into lines a pane draws and the actions the user can take. Text
//! from the tracker and the PRs is stripped of control characters before it is shown. Nothing here runs a command:
//! an [`Action`] is a value the shell carries out.

use ob_proto::gui::{PrStatus, Top, TopButton, TopItem, TopLink, TopPr};

use crate::key::{plain, workspace};

/// How a line is coloured, from what the server classified.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// Merged.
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

/// What a lineage line names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Subject {
    /// A pull request.
    Pr,
    /// A work item.
    Item,
    /// A link with neither.
    Other,
}

/// One line of the lineage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line<'model> {
    /// What it is.
    pub subject: Subject,
    /// The text.
    pub label: String,
    /// Where it opens: only an `http` or `https` link, so a tracker cannot make the shell open a file or an app.
    pub url: Option<&'model str>,
    /// Its colour.
    pub tone: Tone,
    /// Short facts after the label: draft, layer, review decision, threads, behind, checks pending.
    pub badges: Vec<String>,
}

/// One configured button.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ButtonLine<'model> {
    /// `<repo>/<id>`, what an action names.
    pub key: &'model str,
    /// The button's text: what its `status` command printed, else its id.
    pub text: String,
    /// The colour its `status` command asked for.
    pub color: Option<&'model str>,
}

/// What the user can ask of the pane. The shell carries it out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action<'model> {
    /// Open a link.
    Open(&'model str),
    /// Read the workspace's PRs and buttons again.
    Refresh(&'model str),
    /// Press the configured button with this key.
    Press(&'model str),
}

/// An HTTP request on the server's socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// `POST` for a refresh.
    pub method: &'static str,
    /// The path.
    pub path: String,
}

/// The tone of a classified PR.
#[must_use]
pub const fn tone_of(status: &PrStatus) -> Tone {
    match status {
        PrStatus::Merged => Tone::Merged,
        PrStatus::Mergeable => Tone::Good,
        PrStatus::Failing | PrStatus::Conflict => Tone::Bad,
        PrStatus::Pending | PrStatus::Blocked => Tone::Warn,
        PrStatus::Closed | PrStatus::Unknown | PrStatus::Unrecognized(_) => Tone::Muted,
    }
}

/// `text` between `before` and `after`, or nothing when it is empty.
fn around(text: &str, before: &str, after: &str) -> String {
    if text.is_empty() {
        String::new()
    } else {
        format!("{before}{text}{after}")
    }
}

/// A work item's text: the id, then the status in brackets and the title when known.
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
    let tone = link.status.as_ref().map_or(Tone::Muted, tone_of);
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
        badges,
    }
}

/// The lineage lines, in the server's order.
#[must_use]
pub fn lines(top: &Top) -> Vec<Line<'_>> {
    top.links.iter().map(line_of).collect()
}

fn button_line(button: &TopButton) -> ButtonLine<'_> {
    let fallback = button.key.rsplit('/').next().unwrap_or(&button.key);
    let text = button.text.as_deref().filter(|text| !text.is_empty());

    ButtonLine {
        key: &button.key,
        text: plain(text.unwrap_or(fallback)),
        color: button.color.as_deref(),
    }
}

/// The buttons, in the config's order.
#[must_use]
pub fn buttons(top: &Top) -> Vec<ButtonLine<'_>> {
    top.buttons.iter().map(button_line).collect()
}

/// The request that carries out a refresh of `ws`; none for a name that is not one workspace.
#[must_use]
pub fn refresh_request(ws: &str) -> Option<Request> {
    workspace(ws).map(|name| Request {
        method: "POST",
        path: format!("/refresh/top/{name}"),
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
