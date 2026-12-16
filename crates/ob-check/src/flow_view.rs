//! What a view run (`--quiet`, `--tail`, `--grep`) prints of a finished check, as the TypeScript text.

use crate::args::{self, Parsed};

/// `DEFAULT_TAIL` of `src/check-output.ts`.
const DEFAULT_TAIL: usize = 40;

const fn is_js_space(ch: char) -> bool {
    ch == '\u{feff}' || (ch.is_whitespace() && ch != '\u{85}')
}

/// `renderOutput` of `src/check-output.ts`: what to print of a finished run's output.
fn render_output(
    output: &str,
    exit: i32,
    quiet: bool,
    tail: Option<usize>,
    grep: Option<&regress::Regex>,
) -> String {
    if exit == 0 && quiet {
        return String::new();
    }

    let text = output.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = text.trim_end_matches(is_js_space).split('\n').collect();
    let kept: Vec<&str> = match grep {
        Some(re) => lines
            .into_iter()
            .filter(|lhs_line| re.find(lhs_line).is_some())
            .collect(),
        None => lines,
    };
    let count = tail.or_else(|| quiet.then_some(DEFAULT_TAIL));
    let cut: &[&str] = match count {
        Some(count) => kept
            .get(kept.len().saturating_sub(count)..)
            .unwrap_or_default(),
        None => &kept,
    };
    let dropped = kept.len() - cut.len();
    let mut shown: Vec<String> = Vec::new();

    if dropped > 0 {
        shown.push(format!(
            "... {dropped} earlier lines not shown (--tail {})",
            count.unwrap_or(0)
        ));
    }
    shown.extend(cut.iter().map(|lhs_line| (*lhs_line).to_owned()));

    shown.join("\n")
}

/// The lines to print for a finished run: its output view, then the pass line of a quiet run.
pub(crate) fn outcome_lines(
    parsed: &Parsed,
    output: &str,
    code: i32,
    elapsed_ms: i64,
    command: &str,
) -> Vec<String> {
    let grep = parsed
        .grep
        .as_deref()
        .and_then(|guard| args::compile_grep(guard).ok());
    let tail = parsed.tail.and_then(|tick| usize::try_from(tick).ok());
    let shown = render_output(output, code, parsed.quiet, tail, grep.as_ref());
    let mut lines = Vec::new();

    if !shown.is_empty() {
        lines.push(shown);
    }
    if code == 0 && parsed.quiet {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a run's length in ms fits f64 exactly"
        )]
        let seconds = (elapsed_ms as f64 / 1_000.0 + 0.5).floor();
        lines.push(format!("overbridge check passed in {seconds}s: {command}"));
    }

    lines
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("a\nb\n", 0, false, (None, None), "a\nb")]
    #[case("a\nb\n", 0, true, (None, None), "")]
    #[case("a\r\nb\rc\n\n", 1, false, (None, None), "a\nb\nc")]
    #[case(
        "1\n2\n3\n4\n",
        1,
        false,
        (Some(2), None),
        "... 2 earlier lines not shown (--tail 2)\n3\n4"
    )]
    #[case(
        "keep 1\ndrop\nkeep 2\n",
        1,
        false,
        (None, Some("keep")),
        "keep 1\nkeep 2"
    )]
    #[case(
        "keep 1\ndrop\nkeep 2\n",
        1,
        false,
        (Some(1), Some("keep")),
        "... 1 earlier lines not shown (--tail 1)\nkeep 2"
    )]
    #[case("", 1, false, (None, None), "")]
    fn renders_output(
        #[case] output: &str,
        #[case] exit: i32,
        #[case] quiet: bool,
        #[case] filter: (Option<usize>, Option<&str>),
        #[case] want: &str,
    ) {
        let (tail, grep) = filter;
        let re = grep.map(|guard| args::compile_grep(guard).unwrap());

        assert_eq!(render_output(output, exit, quiet, tail, re.as_ref()), want);
    }

    #[test]
    fn a_failing_quiet_run_shows_the_last_forty_lines() {
        let output = (1..=50)
            .map(|idx| format!("line {idx}\n"))
            .collect::<Vec<_>>()
            .concat();
        let shown = render_output(&output, 1, true, None, None);

        assert_eq!(
            shown.lines().next(),
            Some("... 10 earlier lines not shown (--tail 40)")
        );
        assert_eq!(shown.lines().last(), Some("line 50"));
    }
}
