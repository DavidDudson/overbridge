//! The held findings' own state and how they draw. It reads no other state: the facts come in as
//! arguments and what the shell must do goes out as effects (`findings_glue.rs`).

use std::rc::Rc;

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    ScrollStrategy, StatefulInteractiveElement as _, Styled as _, div, px,
};
use ob_gui_api::control_ids::{FINDINGS_KEEP, FINDINGS_KEEP_ALL};
use ob_gui_api::metrics::{size, space};
use ob_gui_api::{Key, KeyOutcome, Modifiers, Theme, Token};
use ob_gui_views::{ActionCall, FetchError, FindingAt, FindingsPane, ViewKey, ViewLine};

use super::{Shell, findings_glue};
use crate::controls::button::Button;
use crate::lines_view;
use crate::table_view::{self, Scrolls};
use crate::top_host::Prefetched;

/// Who has the keyboard after the diff shows a finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Then {
    Stay,
    Diff,
}

/// What the shell does for the findings.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Effect {
    Post {
        ws: String,
        call: ActionCall,
    },
    Show {
        ws: String,
        at: FindingAt,
        then: Then,
    },
    /// Gives the keyboard back to the agent.
    Leave,
}

/// A pointer press on the drawn findings.
pub(super) enum Press {
    Toggle,
    ToggleAll,
    Sort(usize),
    Pick(String),
}

#[derive(Default)]
pub(super) struct FindingsHost {
    model: FindingsPane,
    scrolls: Scrolls,
    /// Whether the table was last given the keyboard.
    keys: bool,
}

impl FindingsHost {
    /// The read wanted now that `shown` is the review workspace on screen.
    pub(super) fn want(&mut self, shown: &str) -> Option<ViewKey> {
        self.model.want(Some(shown))
    }

    pub(super) fn wants(&self, key: &ViewKey) -> bool {
        matches!(key, ViewKey::Held(ws) if self.model.ws() == Some(ws))
    }

    /// Marks the read old. True when it is the one shown.
    pub(super) fn changed(&mut self, ws: &str) -> bool {
        self.model.changed(ws)
    }

    pub(super) const fn stale(&mut self) {
        self.model.stale();
    }

    /// True when the read changed what the table of `ws` draws.
    pub(super) fn read(&mut self, key: &ViewKey, body: &Result<String, FetchError>) -> bool {
        let ViewKey::Held(ws) = key else {
            return false;
        };
        let fetch = Prefetched {
            path: key.path(),
            body: body.clone(),
        };

        self.model.apply(ws, &fetch)
    }

    /// Whether it has the keys while `free` is the workspace whose drawn table may take them.
    pub(super) fn focused(&self, free: &str) -> bool {
        // the table still holds the last review's rows until this one's read lands
        self.keys && self.model.ws() == Some(free)
    }

    pub(super) const fn take_keys(&mut self) {
        self.keys = true;
    }

    pub(super) const fn release(&mut self) {
        self.keys = false;
    }

    pub(super) fn posted(&mut self, ws: &str, result: &Result<(), String>) {
        self.model
            .posted(ws, &result.clone().map(|()| String::new()));
    }

    /// What a key does with the table focused, or `None` when the table leaves it.
    pub(super) fn key(&mut self, key: &Key, shown: Option<&str>) -> Option<Vec<Effect>> {
        let plain = key.modifiers == Modifiers::NONE;
        if plain && key.name == "escape" {
            self.release();
            return Some(vec![Effect::Leave]);
        }
        if plain && key.name == "enter" {
            return Some(self.show(shown, Then::Diff).into_iter().collect());
        }
        let before = self.model.table().selected;
        let used = self.model.key(key) == KeyOutcome::Consumed;
        let post = self.post();
        let after = self.model.table().selected;
        let moved = after.filter(|_| after != before);
        if let Some(row) = moved {
            self.scrolls
                .list
                .scroll_to_item(row, ScrollStrategy::Nearest);
        }
        // a sort moves the row, not the pick
        let show = moved
            .filter(|_| matches!(key.name.as_str(), "j" | "k" | "g" | "up" | "down"))
            .and_then(|_| self.show(shown, Then::Stay));

        used.then(|| post.into_iter().chain(show).collect())
    }

    pub(super) fn press(&mut self, press: Press, shown: Option<&str>) -> Option<Effect> {
        match press {
            Press::Toggle => self.model.toggle(),
            Press::ToggleAll => self.model.toggle_all(),
            Press::Sort(column) => self.model.sort_by(column),
            Press::Pick(id) => {
                self.model.select(&id);
                return self.show(shown, Then::Stay);
            }
        }

        self.post()
    }

    fn post(&mut self) -> Option<Effect> {
        let call = self.model.take_call()?;
        let ws = self.model.ws()?.to_owned();

        Some(Effect::Post { ws, call })
    }

    fn show(&self, shown: Option<&str>, then: Then) -> Option<Effect> {
        Some(Effect::Show {
            ws: shown?.to_owned(),
            at: self.model.at()?,
            then,
        })
    }
}

fn buttons(host: &FindingsHost, theme: &Theme, cx: &Context<'_, Shell>) -> AnyElement {
    let table = host.model.table();
    let kept = table
        .selected
        .and_then(|at| table.rows.get(at))
        .and_then(|row| row.cells.last())
        .map(|state| state.text != "dropped");
    let weak = cx.weak_entity();
    let keep = Button::new(
        "findings-keep",
        if kept == Some(true) { "Drop" } else { "Keep" },
        theme,
    )
    .disabled(kept.is_none())
    .on_press(FINDINGS_KEEP, move |_, window, cx| {
        let _gone = weak.update(cx, |shell, cx| {
            findings_glue::press(shell, Press::Toggle, window, cx);
        });
    });
    let weak = cx.weak_entity();
    let all = Button::new("findings-keep-all", "Keep or drop all", theme)
        .disabled(table.rows.is_empty())
        .on_press(FINDINGS_KEEP_ALL, move |_, window, cx| {
            let _gone = weak.update(cx, |shell, cx| {
                findings_glue::press(shell, Press::ToggleAll, window, cx);
            });
        });

    div()
        .flex()
        .flex_none()
        .gap(px(f32::from(space::S8)))
        .p(px(f32::from(space::S8)))
        .child(keep)
        .child(all)
        .into_any_element()
}

pub(super) fn area(
    host: &FindingsHost,
    theme: &Theme,
    on_review: bool,
    cx: &Context<'_, Shell>,
) -> AnyElement {
    if !on_review {
        let none = ViewLine::plain("Only a review workspace holds findings", Token::InkMuted);
        return lines_view::lines(&[none], theme).into_any_element();
    }

    let model = &host.model;
    let table = Rc::new(model.table());
    let status = model.status();
    let detail = model.detail();
    let weak = cx.weak_entity();
    let rows = cx.weak_entity();
    let body = (!table.rows.is_empty()).then(|| {
        table_view::table(
            &table,
            theme,
            &host.scrolls,
            move |column, window, cx| {
                let _gone = weak.update(cx, |shell, cx| {
                    findings_glue::press(shell, Press::Sort(column), window, cx);
                });
            },
            move |id, window, cx| {
                let _gone = rows.update(cx, |shell, cx| {
                    findings_glue::press(shell, Press::Pick(id.to_owned()), window, cx);
                });
            },
        )
    });

    div()
        .size_full()
        .flex()
        .flex_col()
        .capture_any_mouse_down(
            cx.listener(|shell, _, window, cx| findings_glue::take_keys(shell, window, cx)),
        )
        .child(buttons(host, theme, cx))
        .children(body)
        .child(lines_view::listed_wrapping(&status, theme))
        .children((!detail.is_empty()).then(|| {
            div()
                .id("findings-detail")
                .flex_none()
                .max_h(px(f32::from(size::ROW) * 6.0))
                .overflow_y_scroll()
                .p(px(f32::from(space::S8)))
                .child(lines_view::listed_wrapping(&detail, theme))
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use ob_gui_api::{Key, Modifiers};
    use ob_gui_views::{FindingAt, ViewKey};
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::{Value, json};

    use super::{Effect, FindingsHost, Press, Then};

    const HELD: &str = include_str!("../../../proto/fixtures/gui/gui-held.full.json");
    const WS: &str = "app-review-7";

    fn loaded() -> FindingsHost {
        let mut body: Value = serde_json::from_str(HELD).expect("fixture");
        body["newCommits"] = json!(false);
        body["held"]["findings"] = json!([
            {"id": 0, "severity": "nit", "persona": "p", "file": "b.rs", "line": 9,
             "summary": "name", "detail": "", "suggestion": "", "send": false},
        ]);
        let mut host = FindingsHost::default();
        host.want(WS);
        host.read(&ViewKey::Held(WS.to_owned()), &Ok(body.to_string()));
        host.take_keys();
        host
    }

    fn shows(then: Then) -> Effect {
        Effect::Show {
            ws: WS.to_owned(),
            at: FindingAt {
                file: "b.rs".to_owned(),
                line: Some(9),
            },
            then,
        }
    }

    fn pressed(host: &mut FindingsHost, name: &str) -> Option<Vec<Effect>> {
        host.key(
            &Key {
                name: name.to_owned(),
                modifiers: Modifiers::NONE,
            },
            Some(WS),
        )
    }

    #[rstest]
    #[case::a_move_shows_the_code(&["j"], Some(vec![shows(Then::Stay)]))]
    #[case::enter_hands_the_diff_the_keys(&["j", "enter"], Some(vec![shows(Then::Diff)]))]
    #[case::escape_leaves(&["escape"], Some(vec![Effect::Leave]))]
    #[case::an_unknown_key_passes(&["x"], None)]
    fn a_key_asks_the_shell(#[case] keys: &[&str], #[case] want: Option<Vec<Effect>>) {
        let mut host = loaded();

        let last = keys.iter().map(|name| pressed(&mut host, name)).last();

        assert_eq!(last, Some(want));
    }

    #[test]
    fn a_toggle_posts_for_the_workspace_read() {
        let mut host = loaded();
        host.press(Press::Pick("0".to_owned()), Some(WS));

        let effect = host.press(Press::Toggle, Some(WS));

        assert!(matches!(effect, Some(Effect::Post { ws, .. }) if ws == WS));
    }

    #[rstest]
    #[case::read_workspace(WS, true)]
    #[case::another("app-review-8", false)]
    fn it_has_the_keys_only_over_the_rows_it_read(#[case] free: &str, #[case] want: bool) {
        assert_eq!(loaded().focused(free), want);
    }
}
