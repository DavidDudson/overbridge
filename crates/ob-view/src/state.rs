//! The state card of a workspace: `ob-state`'s headline and chips, as the GUI models carry them.

use ob_proto::gui::{StateCard, StateLine, StatePending};
use ob_state::{Facts, Line, Registry, derive};

fn line(drawn: Line) -> StateLine {
    StateLine {
        key: drawn.key,
        class: drawn.class.as_str().to_owned(),
        glyph: drawn.glyph,
        color: drawn.color,
        text: drawn.text,
    }
}

/// The card of the workspace `facts` describe, at `at` epoch ms. The machine's refusals are dropped: they matter to a
/// replay, not to a card.
#[must_use]
pub(crate) fn card(facts: &Facts, at: u64, look: &Registry) -> StateCard {
    let derived = derive(facts, at);
    let drawn = ob_state::card(&derived.state, look);

    StateCard {
        headline: line(drawn.headline),
        chips: drawn.chips.into_iter().map(line).collect(),
        pending: derived
            .state
            .pending
            .iter()
            .map(|(kind, item)| StatePending {
                kind: kind.as_str().to_owned(),
                count: item.count,
                since: item.since,
                detail: item.detail.clone(),
            })
            .collect(),
        progress: None,
    }
}
