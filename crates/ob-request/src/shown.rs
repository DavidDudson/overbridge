// Every non-printable-ASCII character is a \u escape per UTF-16 unit, so no lookalike or direction control hides.
#[must_use]
pub fn escape_arg(text: &str) -> String {
    serde_json::Value::String(text.to_owned())
        .to_string()
        .encode_utf16()
        .map(|unit| match u8::try_from(unit) {
            Ok(byte) if (0x20..=0x7e).contains(&byte) => char::from(byte).to_string(),
            _ => format!("\\u{unit:04x}"),
        })
        .collect()
}

// Numbered one a line, so a space inside an argument cannot pass for a boundary.
#[must_use]
pub fn argv_lines(argv: &[String]) -> Vec<String> {
    argv.iter()
        .enumerate()
        .map(|(at, arg)| format!("[{at}] {}", escape_arg(arg)))
        .collect()
}

#[must_use]
pub const fn heading(permission: bool) -> &'static str {
    if permission {
        "permission prompt (the agent's Claude asks to use this tool; allowing runs nothing here):"
    } else {
        "command (exact argv, run with no shell):"
    }
}

#[must_use]
pub fn origin_lines(tainted: bool, taint: &[String]) -> Vec<String> {
    if !tainted {
        return vec!["no outside text seen this turn. Still read the command".to_owned()];
    }
    let mut lines = vec!["TAINTED: approve once only".to_owned()];

    lines.extend(
        taint
            .iter()
            .map(|reason| format!("- {}", escape_arg(reason))),
    );

    lines
}

#[must_use]
pub fn reason(why: &str) -> String {
    if why.is_empty() {
        "(none)".to_owned()
    } else {
        escape_arg(why)
    }
}

#[must_use]
pub fn claim(text: Option<&str>) -> String {
    text.filter(|text| !text.is_empty()).map_or_else(
        || "not stated".to_owned(),
        |text| format!("agent, unverified: {}", escape_arg(text)),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    Command,
    Sudo,
    Permission,
}

#[must_use]
pub fn waiting(held: Held, open_tasks: usize) -> String {
    let what = match held {
        Held::Permission => {
            "the agent waits on this tool call. Unanswered, it is declined and the agent continues"
        }
        Held::Sudo => "nothing runs here. The agent may work on",
        Held::Command => "nothing runs until you decide. The agent may wait or work on",
    };

    match open_tasks {
        0 => what.to_owned(),
        1 => format!("{what}. 1 task open in this workspace"),
        more => format!("{what}. {more} tasks open in this workspace"),
    }
}

#[must_use]
pub fn script_line(text: &str) -> String {
    text.replace('\t', "    ")
        .encode_utf16()
        .map(|unit| match u8::try_from(unit) {
            Ok(byte) if (0x20..=0x7e).contains(&byte) => char::from(byte).to_string(),
            _ => format!("\\u{unit:04x}"),
        })
        .collect()
}

#[must_use]
pub fn script_warning(outside: usize, cut: bool, more: usize) -> String {
    let cut = if cut { " Only its start is shown." } else { "" };
    let more = if more > 0 {
        format!(" Scripts not shown: {more}.")
    } else {
        String::new()
    };

    format!(
        "Approval does not cover this file: it can change before it runs. Lines marked as reaching outside the worktree: {outside} (a guess from the text).{cut}{more}"
    )
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::plain("git", r#""git""#)]
    #[case::newline("a\nb", r#""a\nb""#)]
    #[case::direction_override("a\u{202e}b", r#""a\u202eb""#)]
    #[case::lookalike("\u{0433}it", r#""\u0433it""#)]
    fn escapes_what_could_hide(#[case] text: &str, #[case] want: &str) {
        assert_eq!(escape_arg(text), want);
    }

    #[rstest]
    #[case::none(None, "not stated")]
    #[case::empty(Some(""), "not stated")]
    #[case::stated(Some("prod\nonly"), r#"agent, unverified: "prod\nonly""#)]
    fn an_agent_claim_is_labelled_and_escaped(#[case] text: Option<&str>, #[case] want: &str) {
        assert_eq!(claim(text), want);
    }

    #[rstest]
    #[case::command(
        Held::Command,
        0,
        "nothing runs until you decide. The agent may wait or work on"
    )]
    #[case::sudo(
        Held::Sudo,
        1,
        "nothing runs here. The agent may work on. 1 task open in this workspace"
    )]
    #[case::permission(
        Held::Permission,
        2,
        "the agent waits on this tool call. Unanswered, it is declined and the agent continues. 2 tasks open in this workspace"
    )]
    fn what_waits_is_worded_by_kind_and_open_tasks(
        #[case] held: Held,
        #[case] open: usize,
        #[case] want: &str,
    ) {
        assert_eq!(waiting(held, open), want);
    }

    #[test]
    fn a_tainted_origin_lists_each_reason_escaped() {
        assert_eq!(
            origin_lines(true, &["read\ta web page".to_owned()]),
            ["TAINTED: approve once only", r#"- "read\ta web page""#]
        );
    }
}
