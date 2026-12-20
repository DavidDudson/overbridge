//! The progress a card carries (`progressOfCard` of `src/state-card.ts`).

use ob_proto::gui::StateCard;
use ob_state::Stage;
use ob_termtext::Color;

use crate::entry::{BarCell, Progress};

/// The progress the server sent with `card`, as the sidebar draws it; none when it sent none. A colour this build has no name for is grey.
#[must_use]
pub fn progress_of_card(card: &StateCard) -> Option<Progress> {
    let sent = card.progress.as_ref()?;
    let bar = sent
        .bar
        .iter()
        .map(|cell| BarCell {
            glyph: cell.glyph.clone(),
            color: Color::from_name(&cell.color)
                .map_or("grey", |_| cell.color.as_str())
                .to_owned(),
        })
        .collect();

    Some(Progress {
        current: sent.current.clone(),
        text: sent.text.clone(),
        mergeable: sent.mergeable,
        bar,
        cells: sent.cells.clone(),
    })
}

/// The state of `stage`'s cell, none for a stage the bar has no cell for.
#[must_use]
pub fn cell_of<'a>(progress: &'a Progress, stage: &str) -> Option<&'a str> {
    let at = Stage::ALL.iter().position(|each| {
        serde_json::to_value(each).is_ok_and(|name| name.as_str() == Some(stage))
    })?;

    progress.cells.get(at).map(String::as_str)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn card(progress: &serde_json::Value) -> StateCard {
        serde_json::from_value(json!({ "headline": { "key": "k", "class": "rest", "glyph": "g", "color": "grey", "text": "t" }, "chips": [], "pending": [], "progress": progress })).expect("card")
    }

    #[test]
    fn the_sent_bar_is_kept_with_unknown_colours_grey() {
        let sent = json!({ "cells": [], "current": "check-fix", "mergeable": false, "closed": false, "text": "check fixes", "bar": [{ "glyph": "a", "color": "green" }, { "glyph": "b", "color": "mauve" }] });
        let got = progress_of_card(&card(&sent)).expect("progress");

        assert_eq!(
            got,
            Progress {
                current: "check-fix".to_owned(),
                text: "check fixes".to_owned(),
                mergeable: false,
                cells: Vec::new(),
                bar: vec![
                    BarCell {
                        glyph: "a".to_owned(),
                        color: "green".to_owned()
                    },
                    BarCell {
                        glyph: "b".to_owned(),
                        color: "grey".to_owned()
                    }
                ]
            }
        );
    }
}
