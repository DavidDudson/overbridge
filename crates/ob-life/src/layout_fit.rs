//! `overbridge layout fit <pane id> <rows>`: record the rows a panel pane needs and fit every panel height to them.
//!
//! The top pane asks for it through the daemon's `fit-heights` action, so the renderer runs no tmux command itself.

use crate::Ctx;
use crate::failure::Failure;

const USAGE: &str = "usage: overbridge layout fit <pane id> <rows>";

/// `%<digits>`, as tmux names a pane.
fn pane_id(text: &str) -> bool {
    text.strip_prefix('%').is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
}

/// `overbridge layout fit`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let [pane, rows] = words else {
        return Err(Failure::say(USAGE));
    };
    let Ok(rows) = rows.parse::<u32>() else {
        return Err(Failure::say(USAGE));
    };
    if !pane_id(pane) {
        return Err(Failure::say(USAGE));
    }
    if ctx.mux.set_pane_rows(pane, rows) && ctx.tabs.fit_heights() {
        Ok(())
    } else {
        Err(Failure::say("no client attached to fit the panel height"))
    }
}

#[cfg(test)]
mod tests {
    use super::pane_id;
    use rstest::rstest;

    #[rstest]
    #[case("%7", true)]
    #[case("%", false)]
    #[case("top", false)]
    #[case("%7a", false)]
    fn a_pane_id_is_a_percent_and_digits(#[case] text: &str, #[case] want: bool) {
        assert_eq!(pane_id(text), want);
    }
}
