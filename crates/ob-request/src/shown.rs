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

/// Printable ASCII as it is, every other UTF-16 unit as `\u` hex.
#[must_use]
pub fn ascii(text: &str) -> String {
    text.encode_utf16()
        .map(|unit| match u8::try_from(unit) {
            Ok(byte) if (0x20..=0x7e).contains(&byte) => char::from(byte).to_string(),
            _ => format!("\\u{unit:04x}"),
        })
        .collect()
}

fn plain(text: &str) -> bool {
    text.chars()
        .all(|ch| ch == '\n' || (' '..='~').contains(&ch))
}

/// A tool call's input, as a permission prompt shows it.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PromptText {
    /// What must be in view to approve.
    pub lines: Vec<String>,
    /// The command, when `lines` shows it exactly as it is.
    pub command: Option<String>,
    /// Long fields, shown below.
    pub more: Vec<String>,
}

/// A command shows as written, unless it holds something that could hide; every other field shows
/// with its name. `description` is the agent's reason and is shown apart.
#[must_use]
pub fn prompt_text(input: &serde_json::Value) -> PromptText {
    let mut out = PromptText::default();
    let command = input["command"].as_str();
    if let Some(command) = command {
        if plain(command) {
            out.command = Some(command.to_owned());
            out.lines.extend(command.split('\n').map(str::to_owned));
        } else {
            out.lines.extend(command.split('\n').map(escape_arg));
        }
    }
    let fields = input.as_object().into_iter().flatten();
    for (name, value) in fields {
        if name == "description" || (name == "command" && command.is_some()) {
            continue;
        }
        let name = ascii(name);
        match value.as_str() {
            Some(text) if text.contains('\n') => {
                let count = text.split('\n').count();
                out.lines.push(format!("{name}: {count} lines, below"));
                out.more.push(format!("{name}:"));
                out.more.extend(text.split('\n').map(ascii));
            }
            Some(text) => out.lines.push(format!("{name}: {}", escape_arg(text))),
            None => out
                .lines
                .push(format!("{name}: {}", ascii(&value.to_string()))),
        }
    }

    out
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
            "the agent waits on this tool call. Unanswered, it is denied and the agent continues"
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

/// How many of a handed command's last output lines its panel shows.
const OUTPUT_ROWS: usize = 30;

/// Drops terminal colour and cursor sequences, which would otherwise show as escaped noise.
fn without_csi(line: &str) -> String {
    let mut parts = line.split('\x1b');
    let first = parts.next().unwrap_or_default().to_owned();

    parts.fold(first, |mut out, part| {
        let rest = part.strip_prefix('[').map_or(part, |sequence| {
            sequence
                .split_once(|ch: char| ('@'..='~').contains(&ch))
                .map_or("", |(_, rest)| rest)
        });
        out.push_str(rest);
        out
    })
}

/// The last lines a handed command printed, escaped.
#[must_use]
pub fn output_lines(output: &str) -> Vec<String> {
    let lines: Vec<&str> = output.lines().collect();

    lines
        .iter()
        .skip(lines.len().saturating_sub(OUTPUT_ROWS))
        .map(|line| script_line(without_csi(line).trim_end()))
        .collect()
}

/// The first web address in `output`, to open a sign-in page. Only `https`, or `http` on this machine.
#[must_use]
pub fn link(output: &str) -> Option<String> {
    output
        .lines()
        .flat_map(|line| {
            without_csi(line)
                .split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .find_map(|word| {
            let word = word.trim_matches(['<', '>', '"', '\'', '(', ')', '.', ',']);
            (web_address(word)
                && !word.contains("***")
                && word.bytes().all(|byte| byte.is_ascii_graphic()))
            .then(|| word.to_owned())
        })
}

/// Whether `word` is an address safe to open: no user part, and `http` only when the host is this machine.
fn web_address(word: &str) -> bool {
    let Some((scheme, rest)) = word.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or_default();
    if authority.is_empty() || authority.contains('@') {
        return false;
    }

    match scheme {
        "https" => true,
        "http" => {
            let (host, port) = authority.split_once(':').unwrap_or((authority, ""));

            matches!(host, "localhost" | "127.0.0.1")
                && port.bytes().all(|byte| byte.is_ascii_digit())
        }
        _ => false,
    }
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
        "the agent waits on this tool call. Unanswered, it is denied and the agent continues. 2 tasks open in this workspace"
    )]
    fn what_waits_is_worded_by_kind_and_open_tasks(
        #[case] held: Held,
        #[case] open: usize,
        #[case] want: &str,
    ) {
        assert_eq!(waiting(held, open), want);
    }

    #[rstest]
    #[case::command(
        serde_json::json!({"command": "ls\nrm x", "description": "list", "timeout": 5}),
        &["ls", "rm x", "timeout: 5"], Some("ls\nrm x"), &[]
    )]
    #[case::hidden_text(
        serde_json::json!({"command": "ls\u{202e}"}),
        &[r#""ls\u202e""#], None, &[]
    )]
    #[case::file(
        serde_json::json!({"content": "a\nb", "file_path": "f"}),
        &["content: 2 lines, below", r#"file_path: "f""#], None, &["content:", "a", "b"]
    )]
    fn a_prompt_shows_every_field_of_its_input(
        #[case] input: serde_json::Value,
        #[case] lines: &[&str],
        #[case] command: Option<&str>,
        #[case] more: &[&str],
    ) {
        let text = prompt_text(&input);

        assert_eq!(text.lines, lines);
        assert_eq!(text.command.as_deref(), command);
        assert_eq!(text.more, more);
    }

    #[rstest]
    #[case::sign_in(
        "Open (https://id.example/device?c=AB).\n",
        Some("https://id.example/device?c=AB")
    )]
    #[case::coloured(
        "\x1b[34mhttp://127.0.0.1:8250/cb\x1b[0m\n",
        Some("http://127.0.0.1:8250/cb")
    )]
    #[case::plain_http_elsewhere("http://id.example http://localhost.evil\n", None)]
    #[case::lookalike("https://\u{435}x.com\n", None)]
    #[case::redacted("https://id.example/device?token=***\n", None)]
    #[case::user_part(
        "http://localhost:@evil.example/ http://127.0.0.1:80@evil.example/\n",
        None
    )]
    fn only_a_safe_web_address_is_offered(#[case] output: &str, #[case] want: Option<&str>) {
        assert_eq!(link(output).as_deref(), want);
    }

    #[test]
    fn output_keeps_its_last_lines_without_colour_codes() {
        let output = (0..31).fold(String::new(), |all, row| {
            format!("{all}\x1b[1m{row}\x1b[0m\n")
        });

        assert_eq!(output_lines(&output).first().map(String::as_str), Some("1"));
        assert_eq!(output_lines(&output).len(), 30);
    }

    #[test]
    fn a_tainted_origin_lists_each_reason_escaped() {
        assert_eq!(
            origin_lines(true, &["read\ta web page".to_owned()]),
            ["TAINTED: approve once only", r#"- "read\ta web page""#]
        );
    }
}
