//! The `gh event listen` hint `gh` prints on stderr for agents, which reaches a PR body when an agent writes back
//! merged output.

const OPENING: &str = "hint: if you need to wait for ";
const CLOSING: &str =
    "- Event subscriptions are in preview and may not be enabled for your account.";

/// The length of the hint `text` starts with, through its last line and the blank lines after it.
fn hint_length(text: &str) -> Option<usize> {
    if !text.starts_with(OPENING) {
        return None;
    }
    let mut length = 0;
    let mut closed = false;

    for line in text.split_inclusive('\n') {
        let words = line.trim();

        if closed && !words.is_empty() {
            break;
        }
        if !closed && words.is_empty() {
            return None;
        }
        closed |= words == CLOSING;
        length = line.len().saturating_add(length);
    }

    closed.then_some(length)
}

/// `body` without any whole hint; none when it holds none.
#[must_use]
pub fn strip_listen_hint(body: &str) -> Option<String> {
    let mut kept = String::with_capacity(body.len());
    let mut rest = body;
    let mut fence: Option<&str> = None;

    while !rest.is_empty() {
        if fence.is_none()
            && let Some(length) = hint_length(rest)
        {
            rest = rest.split_at(length).1;

            continue;
        }
        let line = rest.split_inclusive('\n').next().unwrap_or(rest);
        let after = rest.split_at(line.len()).1;
        let marker = ["```", "~~~"]
            .into_iter()
            .find(|marker| line.trim_start().starts_with(marker));

        fence = match (fence, marker) {
            (None, opened) => opened,
            (Some(open), Some(closed)) if open == closed => None,
            (open, _) => open,
        };

        kept.push_str(line);
        rest = after;
    }

    (kept.len() < body.len()).then_some(kept)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    const HINT: &str = "hint: if you need to wait for this pull request to be reviewed, use this instead of polling:\n    gh event listen --resource u\n  - See `gh event listen --help` for other event types.\n  - Event subscriptions are in preview and may not be enabled for your account.\n";

    #[rstest]
    #[case::on_top("{hint}**Title**\nmore", Some("**Title**\nmore"))]
    #[case::at_the_end("top\n{hint}", Some("top\n"))]
    #[case::twice_with_blanks("{hint}\n{hint}body", Some("body"))]
    #[case::none("top\nhint: run it\n", None)]
    #[case::quoted("see `{hint}`", None)]
    #[case::fenced("```\n{hint}```\n", None)]
    #[case::after_a_fence("~~~\nx\n~~~\n{hint}end", Some("~~~\nx\n~~~\nend"))]
    #[case::unfinished("hint: if you need to wait for review\n\nbody", None)]
    fn strips_whole_hints_only(#[case] body: &str, #[case] want: Option<&str>) {
        let body = body.replace("{hint}", HINT);

        assert_eq!(strip_listen_hint(&body).as_deref(), want);
    }

    #[test]
    fn strips_a_hint_with_carriage_returns() {
        let body = format!("{}body", HINT.replace('\n', "\r\n"));

        assert_eq!(strip_listen_hint(&body).as_deref(), Some("body"));
    }
}
