use std::path::PathBuf;
use std::time::Duration;

use gpui::ScrollHandle;
use ob_gui_api::{Header, HeaderPr, PrState};
use ob_gui_views::FetchError;
use serde_json::{Value, json};
use url::Url;

use crate::daemon::Reply;
use crate::pr_header;

pub(crate) const PATH: &str = "/ci/logs";
pub(crate) const LIMIT: Duration = Duration::from_secs(110);
pub(crate) const NOTHING_FAILED: &str = "No failed check";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) number: u64,
    slug: String,
}

impl Target {
    pub(crate) fn body(&self) -> String {
        json!({ "slug": self.slug, "pr": self.number.to_string() }).to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum State {
    Loading,
    Read(String),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Source {
    Checks(Target),
    App { label: String, path: PathBuf },
}

impl Source {
    pub(crate) fn title(&self) -> String {
        match self {
            Self::Checks(target) => format!("Failed log: PR #{}", target.number),
            Self::App { label, .. } => format!("Log: {label}"),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct PrLog {
    pub(crate) source: Source,
    pub(crate) state: State,
    pub(crate) scroll: ScrollHandle,
}

impl PrLog {
    pub(crate) fn loading(source: Source) -> Self {
        Self {
            source,
            state: State::Loading,
            scroll: ScrollHandle::new(),
        }
    }
}

pub(crate) fn failing(header: &Header) -> Option<&HeaderPr> {
    let failed = |pr: &&HeaderPr| {
        pr.checks
            .as_ref()
            .is_some_and(|checks| !checks.failing.is_empty())
    };

    let open =
        |pr: &&HeaderPr| !matches!(pr.state, PrState::Merged | PrState::Closed) && failed(pr);

    pr_header::lead(header).filter(open).or_else(|| {
        header
            .repos
            .iter()
            .flat_map(|repo| repo.prs.iter())
            .find(open)
    })
}

fn slug_of(url: &str) -> Option<String> {
    let page = Url::parse(url).ok()?;
    let mut parts = page.path_segments()?;
    let (owner, name, kind) = (parts.next()?, parts.next()?, parts.next()?);

    (!owner.is_empty() && !name.is_empty() && kind == "pull").then(|| format!("{owner}/{name}"))
}

pub(crate) fn target(header: &Header) -> Option<Target> {
    let pr = failing(header)?;

    Some(Target {
        number: pr.number,
        slug: slug_of(&pr.url)?,
    })
}

pub(crate) fn read(reply: Result<Reply, FetchError>) -> State {
    let reply = match reply {
        Ok(reply) => reply,
        Err(error) => return State::Failed(error.to_string()),
    };
    let body: Value = serde_json::from_str(&reply.body).unwrap_or_default();
    let said = |key: &str| body.get(key).and_then(Value::as_str);

    let why = || {
        said("reason").or_else(|| said("error")).map_or_else(
            || format!("Server answered {}", reply.status),
            str::to_owned,
        )
    };
    let shown = |text: &str| {
        State::Read(
            text.chars()
                .filter(|part| !part.is_control() || matches!(part, '\n' | '\t'))
                .collect(),
        )
    };

    said("text").map_or_else(|| State::Failed(why()), shown)
}

#[cfg(test)]
mod tests {
    use ob_gui_views::header;
    use pretty_assertions::assert_eq;

    use super::*;

    fn read_header(text: &str) -> Header {
        header(&serde_json::from_str(text).expect("fixture parses"))
    }

    #[test]
    fn a_failing_pr_is_asked_for_by_slug_and_number() {
        let header = read_header(include_str!(
            "../../../proto/fixtures/gui/gui-top.failing.json"
        ));
        let got = target(&header).map(|target| target.body());

        assert_eq!(got.as_deref(), Some(r#"{"slug":"o/app","pr":"7"}"#));
    }

    #[test]
    fn green_checks_have_no_log() {
        let header = read_header(include_str!(
            "../../../proto/fixtures/gui/gui-top.stacked.json"
        ));

        assert_eq!(target(&header), None);
    }

    #[test]
    fn a_merged_pr_that_failed_offers_no_log() {
        let mut header = read_header(include_str!(
            "../../../proto/fixtures/gui/gui-top.failing.json"
        ));
        for pr in header.repos.iter_mut().flat_map(|repo| repo.prs.iter_mut()) {
            pr.state = PrState::Merged;
        }

        assert_eq!(target(&header), None);
    }

    #[test]
    fn a_reply_becomes_the_panel_state() {
        let failed = |why: &str| State::Failed(why.to_owned());
        let cases = [
            (
                200,
                r#"{"ok":true,"text":"a\r\n\tb"}"#,
                State::Read("a\n\tb".to_owned()),
            ),
            (
                200,
                r#"{"ok":false,"reason":"rate limited"}"#,
                failed("rate limited"),
            ),
            (400, r#"{"error":"bad request"}"#, failed("bad request")),
            (502, "", failed("Server answered 502")),
        ];

        for (status, body, want) in cases {
            let reply = Reply {
                status,
                body: body.to_owned(),
            };

            assert_eq!(read(Ok(reply)), want);
        }
    }
}
