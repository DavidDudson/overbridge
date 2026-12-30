//! What an agent did in the browser, in the words the window lists. Never the text it typed or the query of an address.

use std::collections::VecDeque;

use serde_json::{Value, json};

/// The steps kept; older ones are only counted.
const KEPT: usize = 50;
/// The characters of an address a step shows.
const PATH_CHARS: usize = 60;

/// The step a request makes; none for one that only moves the pointer or releases a key.
pub(crate) fn step_of(method: &str, params: Option<&Value>) -> Option<String> {
    let kind = params
        .and_then(|params| params.get("type"))
        .and_then(Value::as_str);
    let url = || {
        params
            .and_then(|params| params.get("url"))
            .and_then(Value::as_str)
    };
    let words = |text: &str| Some(text.to_owned());

    match (method, kind) {
        ("Page.navigate", _) => url().map(|url| format!("Open {}", place(url))),
        ("Target.createTarget", _) => words("Open a tab"),
        ("Page.reload", _) => words("Reload"),
        ("Page.navigateToHistoryEntry", _) => words("Go back or forward"),
        ("Page.captureScreenshot", _) => words("Take a screenshot"),
        ("Runtime.evaluate" | "Runtime.callFunctionOn" | "Accessibility.getFullAXTree", _) => {
            words("Read the page")
        }
        ("Input.dispatchMouseEvent", Some("mousePressed")) => words("Click"),
        ("Input.dispatchMouseEvent", Some("mouseWheel")) => words("Scroll"),
        ("Input.dispatchTouchEvent", Some("touchStart")) => words("Tap"),
        ("Input.insertText", _) | ("Input.dispatchKeyEvent", Some("keyDown" | "rawKeyDown")) => {
            words("Type")
        }
        _ => None,
    }
}

/// The path of an address, or its host at the root: a query can carry a token.
fn place(url: &str) -> String {
    let bare = url.split(['?', '#']).next().unwrap_or_default();
    let rest = bare.split_once("://").map_or(bare, |(_, rest)| rest);
    let (authority, _) = rest.split_once('/').unwrap_or((rest, ""));
    let rest = authority
        .rfind('@')
        .map_or(rest, |at| rest.split_at(at.saturating_add(1)).1);
    let path = rest
        .find('/')
        .map(|at| rest.split_at(at))
        .filter(|(_, path)| *path != "/")
        .map_or_else(|| rest.trim_end_matches('/'), |(_, path)| path);

    path.chars()
        .filter(|one| !one.is_control())
        .take(PATH_CHARS)
        .collect()
}

#[derive(Debug, Clone)]
struct Step {
    what: String,
    started_ms: u64,
    /// Until the next step started; none for the newest.
    took_ms: Option<u64>,
}

/// The steps of one run of an agent, oldest first.
#[derive(Debug, Default)]
pub(crate) struct StepLog {
    steps: VecDeque<Step>,
    count: usize,
}

impl StepLog {
    /// Returns whether the list changed: typing, scrolling, reading and screenshots go on as one step.
    pub(crate) fn record(&mut self, what: String, at_ms: u64) -> bool {
        if let Some(last) = self.steps.back_mut() {
            let goes_on = last.what == what
                && ["Type", "Scroll", "Read the page", "Take a screenshot"]
                    .contains(&what.as_str());

            if goes_on {
                return false;
            }

            last.took_ms = Some(at_ms.saturating_sub(last.started_ms));
        }

        self.steps.push_back(Step {
            what,
            started_ms: at_ms,
            took_ms: None,
        });
        self.count = self.count.saturating_add(1);

        if self.steps.len() > KEPT {
            self.steps.pop_front();
        }

        true
    }

    /// Every step of the run, the dropped ones included.
    pub(crate) const fn count(&self) -> usize {
        self.count
    }

    pub(crate) fn rows(&self) -> Value {
        self.steps
            .iter()
            .map(|step| json!({"what": step.what, "ms": step.took_ms}))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::path("Page.navigate", json!({"url": "http://a.test:3000/pricing?token=s3cret#top"}), Some("Open /pricing"))]
    #[case::root("Page.navigate", json!({"url": "http://127.0.0.1:3000/"}), Some("Open 127.0.0.1:3000"))]
    #[case::userinfo("Page.navigate", json!({"url": "http://me:pw@a.test/"}), Some("Open a.test"))]
    #[case::typed("Input.insertText", json!({"text": "hunter2"}), Some("Type"))]
    #[case::click("Input.dispatchMouseEvent", json!({"type": "mousePressed"}), Some("Click"))]
    #[case::moved("Input.dispatchMouseEvent", json!({"type": "mouseMoved"}), None)]
    #[case::key_up("Input.dispatchKeyEvent", json!({"type": "keyUp"}), None)]
    #[case::housekeeping("Network.enable", json!({}), None)]
    fn a_request_is_named_without_what_it_carries(
        #[case] method: &str,
        #[case] params: Value,
        #[case] step: Option<&str>,
    ) {
        assert_eq!(step_of(method, Some(&params)).as_deref(), step);
    }

    #[test]
    fn a_step_takes_until_the_next_one_and_typing_is_one_step() {
        let mut log = StepLog::default();

        for (what, at) in [
            ("Click", 100),
            ("Type", 900),
            ("Type", 950),
            ("Click", 2_000),
        ] {
            log.record(what.to_owned(), at);
        }

        assert_eq!(
            log.rows(),
            json!([
                {"what": "Click", "ms": 800},
                {"what": "Type", "ms": 1100},
                {"what": "Click", "ms": null},
            ])
        );
        assert_eq!(log.count(), 3);
    }
}
