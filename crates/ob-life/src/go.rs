//! `go <n>|<name>|next|prev`: switch to a tab and focus its Claude pane (the twin of `src/go.ts`).
//!
//! Numbers follow the sidebar's digits, so the order is the sidebar's (`order.rs`); the session is reached by name from outside tmux.

use serde_json::Value;

use crate::Ctx;
use crate::args::parse;
use crate::failure::Failure;
use crate::order::{is_removing, pinned, sidebar_tabs};
use crate::state::read_state_value;

const USAGE: &str = "usage: overbridge go <n>|<name>|next|prev";

/// The digits `digits` as JavaScript's `String(Number(digits))` shows them: a double, in exponent form from 1e21, `Infinity` past its range.
fn js_number(digits: &str) -> String {
    let value: f64 = digits.parse().unwrap_or(f64::INFINITY);

    if value.is_infinite() {
        "Infinity".to_owned()
    } else if value < 1e21 {
        format!("{value}")
    } else {
        format!("{value:e}").replacen('e', "e+", 1)
    }
}

/// The tab `arg` asks for among `tabs`, or why not.
fn pick(
    tabs: &[String],
    current: Option<&str>,
    arg: &str,
    pinned: usize,
) -> Result<String, Failure> {
    if !arg.is_empty() && arg.bytes().all(|byte| byte.is_ascii_digit()) {
        let numbered = tabs.len().saturating_sub(pinned);
        // a number too big for usize is past the end of any list
        let found = arg
            .parse::<usize>()
            .ok()
            .and_then(|number| number.checked_sub(1))
            .filter(|index| *index < numbered)
            .and_then(|index| tabs.get(pinned.saturating_add(index)));

        return found.cloned().ok_or_else(|| {
            Failure::say(format!(
                "no workspace {}: {numbered} workspace{}",
                js_number(arg),
                if numbered == 1 { "" } else { "s" }
            ))
        });
    }

    if arg == "next" || arg == "prev" {
        let at = current
            .and_then(|tab| tabs.iter().position(|each| each == tab))
            .ok_or_else(|| Failure::say("not on a tab"))?;

        if tabs.len() < 2 {
            return Err(Failure::say("only one tab"));
        }
        let step = if arg == "next" {
            1
        } else {
            tabs.len().saturating_sub(1)
        };

        return at
            .saturating_add(step)
            .checked_rem(tabs.len())
            .and_then(|index| tabs.get(index))
            .cloned()
            // the remainder is none only for no tabs, and a current tab was found in them
            .ok_or_else(|| Failure::say("only one tab"));
    }

    if tabs.iter().any(|tab| tab == arg) {
        return Ok(arg.to_owned());
    }
    let orchestration = format!("@{arg}");

    if crate::layout::ORCHESTRATION
        .iter()
        .any(|(tab, _pane)| *tab == orchestration)
        && tabs.contains(&orchestration)
    {
        return Ok(orchestration);
    }

    Err(Failure::say(format!("no tab '{arg}'")))
}

/// Why a workspace named `arg` has no tab, and what opens it; empty when state holds no such workspace.
fn tabless_hint(ctx: &Ctx<'_>, arg: &str) -> String {
    let state = read_state_value(ctx).ok().flatten();
    let Some(record) = state
        .as_ref()
        .and_then(|root| root.get("workspaces"))
        .and_then(|all| all.get(arg))
        .and_then(Value::as_object)
    else {
        return String::new();
    };

    if is_removing(record, ctx.now_ms) {
        format!(": {arg} is being removed")
    } else if record.contains_key("iceboxed") {
        format!(": {arg} is iceboxed; `overbridge thaw {arg}` reopens it")
    } else {
        format!(": {arg} has no tab; `overbridge tab {arg}` opens it")
    }
}

/// `overbridge go`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(words, &[], &[])?;
    let [arg] = parsed.positionals.as_slice() else {
        return Err(Failure::say(USAGE));
    };
    let list = sidebar_tabs(ctx, &ctx.mux.tabs())?;
    let tab = pick(&list, ctx.mux.current_tab().as_deref(), arg, pinned())
        .map_err(|failure| Failure::say(format!("{failure}{}", tabless_hint(ctx, arg))))?;
    let moved = ctx.mux.go_to_tab(&tab, None);

    if !moved.ok {
        let why = moved.error.as_deref().filter(|text| !text.is_empty());

        return Err(Failure::say(
            format!("could not switch to {tab}: {}", why.unwrap_or("no session"))
                .trim()
                .to_owned(),
        ));
    }
    let title = format!("{tab} · claude");

    if let Some(pane) = ctx
        .mux
        .list_panes()
        .into_iter()
        .find(|pane| !pane.exited && pane.tab == tab && pane.title == title)
    {
        // a pane that already has focus can refuse; the switch stands
        match ctx.mux.focus_pane(&pane.id) {
            true | false => {}
        }
    }
    drop(writeln!(ctx.out, "→ {tab}"));

    Ok(())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::pick;

    fn tabs() -> Vec<String> {
        ["@root", "a", "b"].map(str::to_owned).to_vec()
    }

    #[rstest]
    #[case::first("1", Some("a"), Ok("a"))]
    #[case::second("2", Some("a"), Ok("b"))]
    #[case::past_the_end("3", Some("a"), Err("no workspace 3: 2 workspaces"))]
    #[case::zero("0", Some("a"), Err("no workspace 0: 2 workspaces"))]
    #[case::leading_zero_prints_the_number("007", Some("a"), Err("no workspace 7: 2 workspaces"))]
    #[case::name("b", Some("a"), Ok("b"))]
    #[case::orchestration_by_full_name("@root", Some("a"), Ok("@root"))]
    #[case::orchestration_by_short_name("root", Some("a"), Ok("@root"))]
    #[case::unknown("zzz", Some("a"), Err("no tab 'zzz'"))]
    #[case::next("next", Some("a"), Ok("b"))]
    #[case::next_wraps("next", Some("b"), Ok("@root"))]
    #[case::prev_wraps("prev", Some("@root"), Ok("b"))]
    #[case::prev("prev", Some("b"), Ok("a"))]
    #[case::no_current_tab("next", None, Err("not on a tab"))]
    #[case::stale_current_tab("prev", Some("gone"), Err("not on a tab"))]
    fn a_target_is_picked_by_the_sidebars_order(
        #[case] arg: &str,
        #[case] current: Option<&str>,
        #[case] want: Result<&str, &str>,
    ) {
        let got = pick(&tabs(), current, arg, 1).map_err(|failure| failure.to_string());

        assert_eq!(got, want.map(str::to_owned).map_err(str::to_owned));
    }

    #[rstest]
    #[case::exact("9007199254740993", "9007199254740992")]
    #[case::beyond_a_u64("123456789012345678901", "123456789012345680000")]
    #[case::exponent_form("1000000000000000000000", "1e+21")]
    #[case::exponent_digits("12345600000000000000000000", "1.23456e+25")]
    #[case::past_the_double_range(&"9".repeat(400), "Infinity")]
    fn a_huge_number_is_printed_as_javascript_prints_it(#[case] digits: &str, #[case] want: &str) {
        assert_eq!(super::js_number(digits), want);
        assert_eq!(
            pick(&tabs(), Some("a"), digits, 1).map_err(|failure| failure.to_string()),
            Err(format!("no workspace {want}: 2 workspaces"))
        );
    }

    #[test]
    fn one_tab_has_nowhere_to_cycle_and_one_workspace_is_singular() {
        let one = ["a".to_owned()];

        assert_eq!(
            pick(&one, Some("a"), "next", 0).map_err(|failure| failure.to_string()),
            Err("only one tab".to_owned())
        );
        assert_eq!(
            pick(&one, Some("a"), "2", 0).map_err(|failure| failure.to_string()),
            Err("no workspace 2: 1 workspace".to_owned())
        );
    }
}
