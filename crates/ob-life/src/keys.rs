//! `keys`: the shared list-key table, the leader chord and the root config's `bindings`.
//!
//! The key tables; `tests/fixtures/key-owners.json` pins their owners.

use std::path::Path;

use ob_mux::script::Leader;
use serde_json::Value;

use crate::Ctx;
use crate::failure::Failure;
use crate::layout::{BAD_LEADER, repos_table};

/// Every key bound to an action; the first key of an action is the one the legend shows (`KEYS`).
const KEYS: &[(&str, &[&str])] = &[
    ("down", &["j", "down"]),
    ("up", &["k", "up"]),
    ("top", &["g"]),
    ("bottom", &["G"]),
    ("enter", &["enter"]),
    ("in", &["l", "right"]),
    ("back", &["escape", "h", "left"]),
    ("filter", &["/"]),
    ("sort", &["s"]),
    ("sort-next", &[">", "]"]),
    ("sort-prev", &["<", "["]),
    ("sort-dir", &["S"]),
    ("next-table", &["tab"]),
    ("prev-table", &["shift-tab"]),
    ("view", &["v"]),
    ("source", &["f"]),
    ("new", &["n"]),
    ("open", &["o"]),
    ("silence", &["x"]),
    ("delete", &["d"]),
    ("freeze", &["z"]),
    ("refresh", &["r"]),
    ("expand", &[" "]),
    ("fold", &["c"]),
    ("quit", &["q", "ctrl-c"]),
    ("post", &["P"]),
    ("approve", &["A"]),
    ("dismiss", &["X"]),
];

/// The keys a top panel button can have, plus the panel's `r` and `o` (`PRESS_KEYS`).
pub(crate) const PRESS_KEYS: &str = "123456789ipuwcetDCbymro";

/// The actions of the panes whose keys a binding may not take (`Keyset`).
const WORKLIST: &[&str] = &[
    "down",
    "up",
    "top",
    "bottom",
    "enter",
    "in",
    "new",
    "open",
    "filter",
    "sort",
    "sort-prev",
    "sort-next",
    "sort-dir",
    "silence",
    "view",
    "refresh",
    "quit",
];
const WORKLIST_DETAIL: &[&str] = &["new", "open", "back", "quit"];
const FROZEN: &[&str] = &[
    "down", "up", "top", "bottom", "freeze", "view", "refresh", "quit",
];
const PRS: &[&str] = &[
    "down",
    "up",
    "top",
    "bottom",
    "enter",
    "expand",
    "next-table",
    "open",
    "silence",
    "refresh",
    "quit",
];
const REVIEWS: &[&str] = &[
    "down",
    "up",
    "top",
    "bottom",
    "enter",
    "expand",
    "next-table",
    "view",
    "post",
    "approve",
    "dismiss",
    "open",
    "sort",
    "silence",
    "refresh",
    "quit",
];

/// The sidebar's own keys and what they do (`SIDEBAR_KEYS`).
const SIDEBAR: &[(&str, &str)] = &[
    ("j", "next tab"),
    ("k", "previous tab"),
    ("h", "tab history back"),
    ("l", "tab history forward"),
    ("q", "quit"),
    ("?", "help"),
    ("a", "next tab needing you"),
    ("p", "the Stats tab"),
    ("A", "the artifacts viewer"),
    ("R", "review proposals"),
    ("f", "focus"),
    ("c", "fold / open this group"),
    ("v", "compact / wide cards"),
    ("z", "freeze"),
    ("d", "kill"),
    ("s", "sort order"),
    ("b", "group by decorator / lanes"),
    ("n", "new workspace"),
    (" ", "expand this card"),
];

/// The Pull Requests pane's own keys: the action keys in order, then the watch keys.
const PR_KEYS: &[(&str, &str)] = &[
    ("m", "merge"),
    ("y", "ready"),
    ("u", "update branch"),
    ("R", "rerun failed"),
    ("A", "auto-merge"),
    ("A", "stop auto-merge"),
    ("w", "pause / resume watch"),
    ("W", "wake workspace"),
];

const PANES: [&str; 3] = ["sidebar", "tickets", "prs"];

/// The one-character keys of the shared table that `keysets` use, with their action (`sharedKeys`).
fn shared_keys(keysets: &[&[&str]]) -> Vec<(&'static str, &'static str)> {
    KEYS.iter()
        .filter(|(action, _)| keysets.iter().any(|keyset| keyset.contains(action)))
        .flat_map(|(action, keys)| {
            keys.iter()
                .filter(|key| key.chars().count() == 1)
                .map(|key| (*key, *action))
        })
        .collect()
}

/// What already uses `key` in `pane`, or none when a binding may take it (`keyOwner`); a later owner of a key wins.
fn key_owner(pane: &str, key: &str) -> Option<String> {
    if key.len() == 1 && key.chars().all(|digit| digit.is_ascii_digit()) {
        return Some("a number key".to_owned());
    }
    let owners: Vec<(&str, &str)> = match pane {
        "sidebar" => SIDEBAR.to_vec(),
        "tickets" => shared_keys(&[WORKLIST, WORKLIST_DETAIL, FROZEN]),
        "prs" => shared_keys(&[PRS, REVIEWS])
            .into_iter()
            .chain(PR_KEYS.iter().copied())
            .collect(),
        _ => Vec::new(),
    };

    owners
        .iter()
        .rev()
        .find(|(owned, _)| *owned == key)
        .map(|(_, owner)| (*owner).to_owned())
}

/// `text` padded with spaces to `width` UTF-16 units, as JavaScript's `padEnd`.
fn pad_end(text: &str, width: usize) -> String {
    let missing = width.saturating_sub(text.encode_utf16().count());

    format!("{text}{}", " ".repeat(missing))
}

/// What a binding does, in one phrase (`actionText`).
fn action_text(binding: &Value) -> String {
    let field = |name: &str| binding.get(name).and_then(Value::as_str);
    let what = field("run").map_or_else(
        || {
            let target = field("to")
                .filter(|to| !to.is_empty())
                .map_or_else(String::new, |to| format!(" → {to}"));

            format!("send: {}{target}", field("send").unwrap_or_default())
        },
        |run| format!("run: {run}"),
    );

    field("prompt").map_or_else(|| what.clone(), |prompt| format!("{what} (asks: {prompt})"))
}

/// The lines for the `bindings` block: one per binding, a conflicting one marked as ignored; none without a block.
fn binding_lines(bindings: Option<&Value>) -> Vec<String> {
    let rows: Vec<String> = PANES
        .iter()
        .flat_map(|pane| {
            bindings
                .and_then(|all| all.get(*pane))
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .map(move |(key, binding)| {
                    let label = binding
                        .get("label")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let head = format!("  {} {key}  {} ", pad_end(pane, 8), pad_end(label, 16));

                    key_owner(pane, key).map_or_else(
                        || format!("{head}{}", action_text(binding)),
                        |owner| format!("{head}ignored: '{key}' is taken by {owner}"),
                    )
                })
        })
        .collect();

    if rows.is_empty() {
        return rows;
    }

    std::iter::once("bindings (root config.yml):".to_owned())
        .chain(rows)
        .collect()
}

/// Whether the file has a top-level `bindings:` key (`hasBindingsBlock`).
fn has_bindings_block(text: &str) -> bool {
    text.lines().any(|line| {
        line.strip_prefix("bindings")
            .is_some_and(|rest| rest.trim_start().starts_with(':'))
    })
}

/// A root config that would not load, as one line: the file by its base name and the error's lines joined (`bindingFault`).
fn binding_fault(message: &str, file: &Path) -> String {
    let base = file
        .file_name()
        .map_or_default(|name| name.to_string_lossy().into_owned());
    let named = message.replace(&file.display().to_string(), &base);
    let joined = named
        .split('\n')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("; ");

    format!("bindings not loaded: {}", flat_line(&joined))
}

/// The `bindings` lines, or why the root config could not be read when it has a block.
fn root_binding_lines(ctx: &Ctx<'_>) -> Vec<String> {
    let file = ctx.env.root.join("config.yml");

    match ob_cli::load_root_layers(&file) {
        Ok(layers) => binding_lines(
            layers
                .to_json()
                .get("bindings")
                .filter(|found| !found.is_null()),
        ),
        Err(error) => {
            let has_block =
                std::fs::read_to_string(&file).is_ok_and(|text| has_bindings_block(&text));

            if has_block {
                vec![binding_fault(&error.to_string(), &file)]
            } else {
                Vec::new()
            }
        }
    }
}

/// `[keys] leader` in repos.toml: `ctrl-space` by default, none for `off` (`leaderKey`).
fn leader_key(ctx: &Ctx<'_>) -> Result<Option<Leader>, Failure> {
    let table = repos_table(ctx)?;
    let bad = || Failure::say(BAD_LEADER);

    match table
        .get("keys")
        .and_then(toml::Value::as_table)
        .and_then(|keys| keys.get("leader"))
    {
        None => Ok(Some(Leader {
            ctrl: true,
            key: "space".to_owned(),
        })),
        Some(toml::Value::String(text)) if text == "off" => Ok(None),
        Some(toml::Value::String(text)) => Leader::parse(text).map(Some).ok_or_else(bad),
        Some(_other) => Err(bad()),
    }
}

/// tmux's name for the leader: `C-Space`, `M-x` (`tmuxKey`).
fn tmux_key(leader: &Leader) -> String {
    let modifier = if leader.ctrl { "C" } else { "M" };
    let key = if leader.key == "space" {
        "Space"
    } else {
        &leader.key
    };

    format!("{modifier}-{key}")
}

/// `keys`: the shared key table, the leader chord and the root config's `bindings`. Arguments are ignored.
pub(crate) fn run(ctx: &mut Ctx<'_>) -> Result<(), Failure> {
    let leader = leader_key(ctx)?;
    let bindings = root_binding_lines(ctx);
    let table = KEYS.iter().map(|(action, keys)| {
        let shown: Vec<&str> = keys
            .iter()
            .map(|key| if *key == " " { "space" } else { key })
            .collect();

        format!("  {} {action}", pad_end(&shown.join(", "), 18))
    });
    let chord = leader.map_or_else(
        || "leader chord: off".to_owned(),
        |held| {
            let presses: Vec<String> = PRESS_KEYS.chars().map(String::from).collect();

            format!(
                "leader chord: {}, then a top panel button key: {}",
                tmux_key(&held),
                presses.join(" ")
            )
        },
    );
    let mut lines: Vec<String> = std::iter::once("shared list keys:".to_owned())
        .chain(table)
        .chain([
            String::new(),
            chord,
            "set `[keys] leader` in repos.toml to change it".to_owned(),
        ])
        .collect();

    if !bindings.is_empty() {
        lines.push(String::new());
        lines.extend(bindings);
    }
    drop(writeln!(ctx.out, "{}", lines.join("\n")));

    Ok(())
}

/// Whether JavaScript's `trim` strips `letter`: its white space and line terminators.
const fn is_js_space(letter: char) -> bool {
    matches!(
        letter,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// `flatLine`: `text` as one line, each run of control characters (newline, carriage return, escape) one space, trimmed.
fn flat_line(text: &str) -> String {
    let mut flat = String::new();
    let mut in_run = false;

    for letter in text.chars() {
        if letter.is_ascii_control() {
            if !in_run {
                flat.push(' ');
            }
            in_run = true;
        } else {
            flat.push(letter);
            in_run = false;
        }
    }

    flat.trim_matches(is_js_space).to_owned()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    use super::{
        KEYS, PANES, PRESS_KEYS, action_text, binding_fault, has_bindings_block, key_owner, pad_end,
    };

    fn fixture() -> Value {
        serde_json::from_str(include_str!("../tests/fixtures/key-owners.json"))
            .expect("the fixture is JSON")
    }

    #[test]
    fn the_key_table_is_the_one_the_panes_use() {
        let table: Vec<Value> = KEYS
            .iter()
            .map(|(action, keys)| serde_json::json!([action, keys]))
            .collect();

        assert_eq!(Value::Array(table), fixture()["table"]);
        let press: String = fixture()["press"]
            .as_array()
            .expect("press is a list")
            .iter()
            .filter_map(Value::as_str)
            .collect();

        assert_eq!(press, PRESS_KEYS);
        // ob-top-run keeps its own copy, which its press test pins to the same literal
        assert_eq!(PRESS_KEYS, "123456789ipuwcetDCbymro");
    }

    #[test]
    fn each_pane_owns_the_keys_the_panes_bind() {
        let fixture = fixture();

        for pane in PANES {
            let owned: serde_json::Map<String, Value> = (33_u8..127)
                .filter_map(|code| {
                    let key = char::from(code).to_string();

                    key_owner(pane, &key).map(|owner| (key, Value::String(owner)))
                })
                .collect();

            assert_eq!(Value::Object(owned), fixture["owners"][pane], "{pane}");
        }
    }

    #[test]
    fn text_is_padded_by_utf16_units() {
        assert_eq!(pad_end("ab", 4), "ab  ");
        assert_eq!(pad_end("note", 2), "note");
        assert_eq!(pad_end("é", 3), "é  ");
        assert_eq!(pad_end("😀", 4), "😀  ");
    }

    #[test]
    fn a_binding_reads_as_its_action() {
        let run = serde_json::json!({ "label": "note", "run": "my-notes", "prompt": "Note" });
        let send = serde_json::json!({ "label": "sync", "send": "/sync", "to": "@root" });
        let bare = serde_json::json!({ "label": "x", "send": "go" });

        assert_eq!(action_text(&run), "run: my-notes (asks: Note)");
        assert_eq!(action_text(&send), "send: /sync → @root");
        assert_eq!(action_text(&bare), "send: go");
    }

    #[test]
    fn a_config_that_does_not_load_says_why_in_one_line() {
        let file = std::path::Path::new("/root/config.yml");

        assert_eq!(
            binding_fault(
                "/root/config.yml: bindings.sidebar.N\n  bad key\n\n  second",
                file
            ),
            "bindings not loaded: config.yml: bindings.sidebar.N; bad key; second"
        );
        assert!(has_bindings_block(
            "version: 1\nbindings :\n  sidebar: {}\n"
        ));
        assert!(!has_bindings_block("version: 1\n  bindings:\n"));
    }
}
