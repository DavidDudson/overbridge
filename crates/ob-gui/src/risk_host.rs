//! The PR header's Risk button: one workspace's agent-risk settings, each a press away from changing.

use gpui::{AnyElement, Context, IntoElement as _, WeakEntity, Window, div};
use gpui::{InteractiveElement as _, ParentElement as _, Styled as _};
use ob_gui_api::HeaderRisk;
use ob_gui_api::control_ids::{RISK_CYCLE, RISK_OPEN, RISK_RESET};
use ob_gui_views::override_call;

use super::{Shell, header_host};
use crate::chords::under_agent;
use crate::controls::button::{Button, Variant};
use crate::lucide::Lucide;
use crate::overlays::context_menu::{Dropped, Entry, Item};

const AGENT: &str = "only you can set this";

#[derive(Default)]
pub(super) struct RiskMenu {
    open: Option<(String, Dropped)>,
    was_open: bool,
}

fn title(rows: &[HeaderRisk]) -> String {
    match rows.iter().filter(|row| row.overridden).count() {
        0 => "Risk".to_owned(),
        1 => "Risk \u{b7} 1 override".to_owned(),
        count => format!("Risk \u{b7} {count} overrides"),
    }
}

fn label(row: &HeaderRisk) -> String {
    let source = if row.overridden {
        "override"
    } else {
        "inherited"
    };

    format!("{}: {} ({source})", row.label, row.value)
}

/// The value to set, or none to reset.
fn set(this: &mut Shell, ws: &str, key: &str, value: Option<&str>, cx: &mut Context<'_, Shell>) {
    if let Err(message) = this.reach.actions.post(&override_call(ws, key, value)) {
        this.report(message);
    }
    cx.notify();
}

fn entries(ws: &str, rows: &[HeaderRisk], shell: &WeakEntity<Shell>) -> Vec<Entry> {
    let held = under_agent();
    let press = |item: Item, control, key: &str, value: Option<&str>| {
        let (ws, key, value) = (ws.to_owned(), key.to_owned(), value.map(str::to_owned));
        let shell = shell.clone();
        let item = if held { item.disabled(AGENT) } else { item };

        Entry::Item(item.on_press(control, move |_, cx| {
            let _gone = shell.update(cx, |shell, cx| {
                set(shell, &ws, &key, value.as_deref(), cx);
            });
        }))
    };

    rows.iter()
        .flat_map(|row| {
            let cycle = press(Item::new(label(row)), RISK_CYCLE, &row.key, Some(&row.next));
            let reset = row.overridden.then(|| {
                let item = Item::new(format!("Reset {}", row.label));

                press(item, RISK_RESET, &row.key, None)
            });

            std::iter::once(cycle).chain(reset)
        })
        .collect()
}

fn click(this: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    if std::mem::take(&mut this.header.risk.was_open) {
        cx.notify();
        return;
    }
    let Some(ws) = this.controller.workspaces().focused().map(str::to_owned) else {
        return;
    };
    let shell = cx.weak_entity();
    let rows = header_host::header(this).risk;
    let menu = Dropped::open(
        &entries(&ws, &rows, &shell),
        &this.launched.theme,
        window,
        cx,
        |shell, cx| {
            shell.header.risk.open = None;
            cx.notify();
        },
    );
    this.header.risk.open = Some((ws, menu));
    cx.notify();
}

/// None while the server sends no settings.
pub(super) fn button(
    this: &Shell,
    ws: &str,
    rows: &[HeaderRisk],
    cx: &Context<'_, Shell>,
) -> Option<AnyElement> {
    if rows.is_empty() {
        return None;
    }
    let shell = cx.weak_entity();
    let button = Button::new("pr-risk", title(rows), &this.launched.theme)
        .in_bar()
        .variant(Variant::Ghost)
        .icon(Lucide::ChevronDown)
        .on_press(RISK_OPEN, move |_, window, cx| {
            let _gone = shell.update(cx, |shell, cx| click(shell, window, cx));
        });
    let pressed = cx.weak_entity();
    let menu = this
        .header
        .risk
        .open
        .as_ref()
        .filter(|(open, _)| open == ws)
        .map(|(_, menu)| menu.hanging(&this.launched.theme));

    Some(
        div()
            .flex_none()
            .capture_any_mouse_down(move |_, _, cx| {
                let _gone = pressed.update(cx, |shell, _| {
                    shell.header.risk.was_open = shell.header.risk.open.is_some();
                });
            })
            .child(button)
            .children(menu)
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use ob_gui_api::HeaderRisk;
    use pretty_assertions::assert_eq;

    use super::{label, title};

    fn row(overridden: bool) -> HeaderRisk {
        HeaderRisk {
            key: "agent.pr-open".to_owned(),
            label: "Open PR as".to_owned(),
            value: "draft".to_owned(),
            overridden,
            next: "ready".to_owned(),
        }
    }

    #[test]
    fn an_override_is_counted_and_told_from_the_inherited_value() {
        assert_eq!(title(&[row(false)]), "Risk");
        assert_eq!(title(&[row(true), row(false)]), "Risk \u{b7} 1 override");
        assert_eq!(label(&row(true)), "Open PR as: draft (override)");
        assert_eq!(label(&row(false)), "Open PR as: draft (inherited)");
    }
}
