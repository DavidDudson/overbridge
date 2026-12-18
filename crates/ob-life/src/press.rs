//! `top press <key> [--ws name]`: queue a button key for the top panel of a tab (`topPress` in `src/top-press.ts`).
//!
//! The press is one `<ms> <key>` line appended to `<meta>/top-press/<tab>`, which the panel of that tab watches and empties.
//! The tab is `--ws`, else the multiplexer's current tab. Unlike TypeScript, which read `top`'s options before the action, the
//! options are read after `press`: `top --ws x press k` is not served.

use std::io::Write as _;

use crate::Ctx;
use crate::args::parse;
use crate::failure::Failure;
use crate::keys::PRESS_KEYS;

const USAGE: &str = "usage: overbridge top press <key> [--ws name]";

/// A tab name is one path segment, so a crafted `--ws` cannot reach outside the press folder.
fn is_tab_name(tab: &str) -> bool {
    !tab.is_empty() && tab != "." && tab != ".." && !tab.contains('/')
}

/// `top press`: the words after `press`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(words, &["ws"], &[]).map_err(|_unreadable| Failure::say(USAGE))?;
    let key = parsed
        .positionals
        .first()
        .filter(|key| !key.is_empty())
        .ok_or_else(|| Failure::say(USAGE))?;
    let tab = parsed
        .value("ws")
        .map(str::to_owned)
        .or_else(|| ctx.mux.current_tab())
        .ok_or_else(|| Failure::say("not on a tab; pass --ws"))?;

    if key.chars().count() != 1 || !PRESS_KEYS.contains(key.as_str()) {
        return Err(Failure::say(format!(
            "'{key}' is not a button key; {USAGE}"
        )));
    }
    if !is_tab_name(&tab) {
        return Err(Failure::say(format!("'{tab}' is not a tab name")));
    }
    let dir = ctx.env.meta().join("top-press");

    std::fs::create_dir_all(&dir).map_err(|error| Failure::say(error.to_string()))?;
    let mut queue = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(dir.join(&tab))
        .map_err(|error| Failure::say(error.to_string()))?;

    // one write, so concurrent presses and the panel's drain never see half a line
    let line = format!("{} {key}\n", ctx.now_ms);

    queue
        .write_all(line.as_bytes())
        .map_err(|error| Failure::say(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::is_tab_name;

    #[test]
    fn a_tab_name_is_one_path_segment() {
        for (name, ok) in [
            ("w1", true),
            ("", false),
            (".", false),
            ("..", false),
            ("a/b", false),
            ("a/", false),
            ("../x", false),
        ] {
            assert_eq!(is_tab_name(name), ok, "{name:?}");
        }
    }
}
