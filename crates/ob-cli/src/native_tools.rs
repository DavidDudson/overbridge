//! `overbridge native-tools ls|md|json|coverage`: the table of tools that replace the CLI through Bash,
//! read from `proto/native-tools.json`, the file `ob-guard` and `ob-mcp` read too.

use serde_json::Value;

use crate::worklist_board::{CommandRunner, Runner};

/// `proto/native-tools.json`, as committed: `json` prints it as it is.
const TABLE: &str = include_str!("../../../proto/native-tools.json");

const USAGE: &str = "usage: overbridge native-tools ls|md|json\n       overbridge native-tools coverage [--hours n]";

const UNREADABLE: &str = "the native-tools table is unreadable";

/// Why `native-tools` printed nothing; its text is the message to print.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NativeToolsError {
    /// The arguments are not a known form.
    #[error("{USAGE}")]
    Usage,
    /// The embedded table does not parse.
    #[error("{UNREADABLE}")]
    Unreadable,
    /// The running binary's path is unknown.
    #[error("native-tools coverage reads `ob history`: cannot find ob")]
    NoExe,
    /// `history --by commands` failed.
    #[error("cannot read `ob history --by commands`")]
    HistoryFailed,
    /// `history --by commands` printed something that is not JSON.
    #[error("`ob history --by commands` printed no JSON")]
    HistoryNotJson,
    /// A count does not fit.
    #[error("a call count is too large")]
    CountTooLarge,
}

/// What the command prints.
///
/// # Errors
/// A `NativeToolsError` when the table is unreadable or the arguments are not a known form.
pub fn run(args: &[&str]) -> Result<String, NativeToolsError> {
    let table = || {
        serde_json::from_str::<Value>(TABLE).map_err(|_unreadable| NativeToolsError::Unreadable)
    };

    match args {
        ["coverage", rest @ ..] => {
            let exe = std::env::current_exe()
                .ok()
                .and_then(|path| path.to_str().map(str::to_owned))
                .ok_or(NativeToolsError::NoExe)?;

            coverage(rest, &CommandRunner, &exe)
        }
        ["ls"] => lines(&table()?).ok_or(NativeToolsError::Unreadable),
        ["md"] => markdown(&table()?).ok_or(NativeToolsError::Unreadable),
        ["json"] => Ok(TABLE.to_owned()),
        _ => Err(NativeToolsError::Usage),
    }
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key)?.as_str()
}

fn list<'a>(value: &'a Value, key: &str) -> Option<&'a Vec<Value>> {
    value.get(key)?.as_array()
}

fn cli(tool: &Value) -> Option<String> {
    let words: Option<Vec<&str>> = list(tool, "cli")?.iter().map(Value::as_str).collect();

    Some(words?.join(" "))
}

/// One tool per line, then the commands that stay Bash.
fn lines(table: &Value) -> Option<String> {
    let server = text(table, "server")?;
    let mut out: Vec<String> = Vec::new();

    for ticket in list(table, "tools")? {
        let head = format!(
            "mcp__{server}__{} [{}]",
            text(ticket, "tool")?,
            text(ticket, "scope")?
        );
        out.push(format!("{head:<48}overbridge {}", cli(ticket)?));
    }
    for state in list(table, "staysShell")? {
        out.push(format!(
            "{:<48}overbridge {}: {}",
            "(stays Bash)",
            text(state, "cli")?,
            text(state, "why")?
        ));
    }

    Some(out.join("\n") + "\n")
}

/// The ``Arguments`` cell of a tool: its positionals, then its flags, or `none`.
fn argument_cell(ticket: &Value) -> Option<String> {
    let mut fields = Vec::new();

    for path in list(ticket, "positionals")? {
        let required = path.get("required").and_then(Value::as_bool) == Some(true);
        fields.push(format!(
            "`{}{}`",
            if required { "" } else { "?" },
            text(path, "name")?
        ));
    }
    for file in list(ticket, "flags")? {
        fields.push(format!("`?{}`", text(file, "name")?));
    }

    Some(if fields.is_empty() {
        "none".to_owned()
    } else {
        fields.join(", ")
    })
}

/// One markdown table row per tool.
fn tool_rows(table: &Value, server: &str) -> Option<Vec<String>> {
    let mut rows: Vec<String> = Vec::new();

    for ticket in list(table, "tools")? {
        rows.push(format!(
            "| `mcp__{server}__{}` | `overbridge {}` | {} | {} |",
            text(ticket, "tool")?,
            cli(ticket)?,
            argument_cell(ticket)?,
            text(ticket, "scope")?
        ));
    }

    Some(rows)
}

/// One bullet per command that stays Bash.
fn shell_rows(table: &Value) -> Option<Vec<String>> {
    let mut shell: Vec<String> = Vec::new();

    for state in list(table, "staysShell")? {
        shell.push(format!(
            "- `overbridge {}`: {}",
            text(state, "cli")?,
            text(state, "why")?
        ));
    }

    Some(shell)
}

/// The table as the markdown `plugin/skills/workspace/tools.md` holds.
fn markdown(table: &Value) -> Option<String> {
    let server = text(table, "server")?;
    let mut out = String::from(
        "# overbridge tools\n\n\
<!-- Generated by `overbridge native-tools md` from proto/native-tools.json. Edits are overwritten. -->\n\n\
Call these instead of running `overbridge ...` through Bash (or `$` in a Code Mode REPL, where `tools.mcp__overbridge__<tool>({...})` is also there). Every\n\
argument is a named field of the tool's input, a `?` field is optional, and nothing needs quoting. The same words in a skill (`overbridge status --all`) mean the tool\n\
of the same name (`mcp__overbridge__status {\"all\":true}`). A workspace's agent sees the `any` and `workspace` rows, the orchestrator the `any` and `orchestrator` rows.\n\n\
| Tool | Replaces | Arguments | Who |\n\
| --- | --- | --- | --- |\n",
    );

    let rows = tool_rows(table, server)?;
    let shell = shell_rows(table)?;

    out.push_str(&rows.join("\n"));
    out.push_str("\n\nStays Bash:\n\n");
    out.push_str(&shell.join("\n"));
    out.push_str("\n\nA command in neither list has no tool yet and still runs in Bash. `overbridge native-tools coverage` says how much of the history the tools cover.\n");

    Some(out)
}

/// The share of movable calls at which the ban is the default.
const BAN_DEFAULT_PERCENT: f64 = 90.0;

/// `native-tools coverage [--hours n]`: the share of the Bash history the table covers, read from `<exe> history --by commands`.
fn coverage(
    args: &[&str],
    runner: &dyn Runner,
    exe: &str,
) -> Result<String, NativeToolsError> {
    let hours = match args {
        [] => "720",
        ["--hours", num]
            if !num.is_empty()
                && num.bytes().all(|second| second.is_ascii_digit())
                && num.bytes().any(|second| second != b'0')
                && num.len() < 9 =>
        {
            num.trim_start_matches('0')
        }
        _ => return Err(NativeToolsError::Usage),
    };
    let out = runner.run(&[
        exe.to_owned(),
        "history".to_owned(),
        "--by".to_owned(),
        "commands".to_owned(),
        "--hours".to_owned(),
        hours.to_owned(),
        "--json".to_owned(),
    ]);

    if !out.ok {
        return Err(NativeToolsError::HistoryFailed);
    }

    let rows: Value = serde_json::from_str(&out.stdout)
        .map_err(|_invalid| NativeToolsError::HistoryNotJson)?;
    let counts = label_counts(&rows).ok_or(NativeToolsError::CountTooLarge)?;
    let table: Value =
        serde_json::from_str(TABLE).map_err(|_unreadable| NativeToolsError::Unreadable)?;

    report(&table, &counts).ok_or(NativeToolsError::CountTooLarge)
}

/// Calls per subcommand from the rows of `history --by commands --json`: Bash rows labelled `overbridge <sub>` or `ws <sub>`, in first-seen order.
fn label_counts(rows: &Value) -> Option<Vec<(String, u64)>> {
    let mut counts: Vec<(String, u64)> = Vec::new();

    for row in rows.as_array().map_or(&[][..], Vec::as_slice) {
        if row.get("source").and_then(Value::as_str) != Some("bash") {
            continue;
        }
        let (Some(label), Some(count)) = (
            row.get("label").and_then(Value::as_str),
            row.get("count").and_then(Value::as_number),
        ) else {
            continue;
        };
        let Some(sub) = label
            .strip_prefix("overbridge ")
            .or_else(|| label.strip_prefix("ws "))
            .filter(|state| !state.is_empty() && !state.contains('\n'))
        else {
            continue;
        };
        // a count must be an exact whole number
        let num = count.as_u64().filter(|num| *num < (1 << 53))?;

        match counts.iter_mut().find(|(line, _)| line == sub) {
            Some(entry) => entry.1 = entry.1.checked_add(num)?,
            None => counts.push((sub.to_owned(), num)),
        }
    }

    // a JavaScript object lists integer-like keys first, in ascending order
    let (mut numeric, rest): (Vec<_>, Vec<_>) = counts.into_iter().partition(|(sub, _)| {
        sub.bytes().all(|digit| digit.is_ascii_digit())
            && sub.len() < 10
            && (sub == "0" || !sub.starts_with('0'))
    });

    numeric.sort_by_key(|(sub, _)| sub.parse::<u64>().unwrap_or(0));
    numeric.extend(rest);

    Some(numeric)
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Class {
    Native,
    Shell,
    Open,
}

/// What the table does with a call labelled `label` (`coverage` in the removed `src/native-tools.ts`).
fn classify(table: &Value, label: &str) -> Option<Class> {
    let words: Vec<&str> = label.split(' ').collect();
    let first_word = *words.first()?;
    let tools = list(table, "tools")?;
    let stays = list(table, "staysShell")?;
    let planned = list(table, "planned")?;
    let stay = stays
        .iter()
        .any(|state| text(state, "cli") == Some(first_word));
    let spec = tools.iter().any(|ticket| {
        list(ticket, "cli").is_some_and(|ch| {
            ch.iter()
                .enumerate()
                .all(|(idx, ws)| ws.as_str().is_some() && words.get(idx).copied() == ws.as_str())
        })
    });
    let first = |value: &Value| {
        list(value, "cli")
            .and_then(|ch| ch.first())
            .and_then(Value::as_str)
            == Some(first_word)
    };
    let whole = words.len() == 1
        && tools.iter().any(first)
        && !planned.iter().any(|path| {
            text(path, "cli").is_some_and(|ch| ch.split(' ').next() == Some(first_word))
        });

    Some(if (!stay && spec) || whole {
        Class::Native
    } else if stay {
        Class::Shell
    } else {
        Class::Open
    })
}

/// `percent` to one decimal as JavaScript's `toFixed(1)` prints it: an exact tie rounds up, where Rust rounds to even.
fn one_decimal(percent: f64) -> String {
    let wide = format!("{percent:.40}");
    let tie = wide.split_once('.').is_some_and(|(_, data)| {
        let mut digits = data.bytes().skip(1);

        digits.next() == Some(b'5') && digits.all(|digit| digit == b'0')
    });

    if tie {
        format!("{:.1}", percent + 1e-9)
    } else {
        format!("{percent:.1}")
    }
}

fn report(table: &Value, counts: &[(String, u64)]) -> Option<String> {
    let (mut native, mut shell, mut open) = (0_u64, 0_u64, 0_u64);
    let mut not_covered: Vec<(&str, u64)> = Vec::new();

    for (label, num) in counts {
        match classify(table, label)? {
            Class::Native => native = native.checked_add(*num)?,
            Class::Shell => shell = shell.checked_add(*num)?,
            Class::Open => {
                open = open.checked_add(*num)?;
                not_covered.push((label, *num));
            }
        }
    }

    let movable = native.checked_add(open)?;
    let (native_f, movable_f) = (
        f64::from(u32::try_from(native).ok()?),
        f64::from(u32::try_from(movable).ok()?),
    );
    let share = if movable == 0 {
        1.0
    } else {
        native_f / movable_f
    };
    let percent = share * 100.0;
    let shown = one_decimal(percent);

    not_covered.sort_by_key(|arg| std::cmp::Reverse(arg.1));

    let mut lines = vec![
        format!(
            "tools cover {shown}% of the {movable} overbridge calls that could move ({native} covered, {open} not); {shell} more are check/shell, which stay Bash"
        ),
        if percent >= BAN_DEFAULT_PERCENT {
            "above 90%: the ban is the default".to_owned()
        } else {
            "below 90%: keep the default at nudge until the open ones have tools".to_owned()
        },
    ];

    if !not_covered.is_empty() {
        let parts: Vec<String> = not_covered
            .iter()
            .map(|(line, num)| format!("{line} {num}"))
            .collect();

        lines.push(format!("not covered: {}", parts.join(", ")));
    }

    Some(lines.join("\n") + "\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worklist_board::Out;
    use pretty_assertions::assert_eq;

    struct Fake(String, std::cell::RefCell<Vec<String>>);

    impl Runner for Fake {
        fn run(&self, cmd: &[String]) -> Out {
            self.1.borrow_mut().extend(cmd.iter().cloned());

            Out {
                ok: true,
                stdout: self.0.clone(),
                stderr: String::new(),
            }
        }
    }

    const HISTORY: &str = r#"[
      {"source":"bash","label":"overbridge check","count":100},
      {"source":"bash","label":"overbridge shell","count":50},
      {"source":"bash","label":"overbridge status","count":80},
      {"source":"bash","label":"ws start","count":10},
      {"source":"check","label":"overbridge status","count":999},
      {"source":"bash","label":"overbridge relaunch","count":5},
      {"source":"bash","label":"overbridge","count":7},
      {"source":"bash","label":"gh pr","count":500}]"#;

    #[test]
    fn coverage_is_the_share_of_movable_calls_with_shell_forms_apart() {
        let fake = Fake(HISTORY.to_owned(), std::cell::RefCell::default());

        assert_eq!(
            coverage(&[], &fake, "ob").unwrap(),
            "tools cover 94.7% of the 95 overbridge calls that could move (90 covered, 5 not); 150 more are check/shell, which stay Bash\nabove 90%: the ban is the default\nnot covered: relaunch 5\n"
        );
        assert_eq!(
            fake.1.borrow().join(" "),
            "ob history --by commands --hours 720 --json"
        );
    }

    #[test]
    fn below_the_share_it_says_to_stay_at_nudge() {
        let fake = Fake(r#"[{"source":"bash","label":"overbridge status","count":1},{"source":"bash","label":"overbridge relaunch","count":9}]"#.to_owned(), std::cell::RefCell::default());
        let text = coverage(&["--hours", "24"], &fake, "ob").unwrap();

        assert_eq!(
            text.lines().nth(1),
            Some("below 90%: keep the default at nudge until the open ones have tools")
        );
        assert_eq!(
            fake.1.borrow().join(" "),
            "ob history --by commands --hours 24 --json"
        );
    }

    #[test]
    fn one_decimal_rounds_an_exact_tie_up_like_javascript() {
        assert_eq!(one_decimal(12.25), "12.3");
        assert_eq!(one_decimal(94.74), "94.7");
        assert_eq!(one_decimal(100.0), "100.0");
    }

    #[test]
    fn a_usage_error_prints_the_usage() {
        let fake = Fake("[]".to_owned(), std::cell::RefCell::default());

        for args in [
            &["--hours", "0"][..],
            &["--hours"],
            &["--hours", "1e1"],
            &["x"],
        ] {
            assert_eq!(
                coverage(args, &fake, "ob"),
                Err(NativeToolsError::Usage),
                "{args:?}"
            );
        }
    }
}
