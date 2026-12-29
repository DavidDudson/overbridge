//! `go <n>|<name>|next|prev`: switches to a tab and focuses its Claude pane.
//!
//! Numbers and order follow the sidebar's (`order.rs`); outside tmux an open window moves instead, else the session is reached by name.

use serde_json::Value;

use crate::Ctx;
use crate::args::parse;
use crate::failure::Failure;
use crate::order::{is_removing, pinned, sidebar_tabs};
use crate::state::{held_phrase, read_state_value};
use crate::window::{self, Window};

const USAGE: &str = "usage: overbridge go <n>|<name>|next|prev";

/// The tab `arg` asks for among `tabs`, or why not.
fn pick(
    tabs: &[String],
    current: Option<&str>,
    arg: &str,
    pinned: usize,
) -> Result<String, Failure> {
    if !arg.is_empty() && arg.bytes().all(|byte| byte.is_ascii_digit()) {
        let number: usize = arg.parse().map_err(|_huge| Failure::Fallback)?;
        let numbered = tabs.len().saturating_sub(pinned);
        let found = number
            .checked_sub(1)
            .filter(|index| *index < numbered)
            .and_then(|index| tabs.get(pinned.saturating_add(index)));

        return found.cloned().ok_or_else(|| {
            Failure::say(format!(
                "no workspace {number}: {numbered} workspace{}",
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
            .ok_or(Failure::Fallback);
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
        format!(
            ": {arg} is {}. `overbridge thaw {arg}` reopens it",
            held_phrase(&ctx.env.meta(), record)
        )
    } else {
        format!(": {arg} has no tab. `overbridge tab {arg}` opens it")
    }
}

/// `overbridge go`. What it cannot read is reported as a message.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    go(ctx, words).map_err(|failure| match failure {
        Failure::Fallback => Failure::say(
            "go: an argument or a state.json record of a shape this command does not read",
        ),
        Failure::Message(text) => Failure::Message(text),
        Failure::Reported => Failure::Reported,
    })
}

fn go(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(words, &[], &[])?;
    let [arg] = parsed.positionals.as_slice() else {
        return Err(Failure::say(USAGE));
    };
    let window = window::of(ctx)?;
    let mut list = sidebar_tabs(ctx, &ctx.mux.tabs())?;
    let (current, skipped) = match &window {
        Window::Tabs => (ctx.mux.current_tab(), pinned()),
        Window::Gui(shown) => {
            list.retain(|tab| window::is_workspace(tab));
            (shown.clone(), 0)
        }
    };
    let tab = pick(&list, current.as_deref(), arg, skipped).map_err(|failure| match failure {
        Failure::Message(text) => Failure::say(format!("{text}{}", tabless_hint(ctx, arg))),
        Failure::Fallback => Failure::Fallback,
        Failure::Reported => Failure::Reported,
    })?;

    if let Window::Gui(_) = window {
        window::ask(ctx, &tab)?;
        drop(writeln!(ctx.out, "→ {tab}"));

        return Ok(());
    }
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
