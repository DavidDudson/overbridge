//! What every view header in the window shares: the room a screen's header has and the menu behind its
//! last button.

use gpui::{
    AnyElement, Context, Div, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, Window, div,
};

use super::Shell;
use crate::controls::icon_button::IconButton;
use crate::controls::view_header::ViewHeader;
use crate::lucide::Lucide;
use crate::overlays::context_menu::{Dropped, Entry};
use ob_gui_api::Theme;
use ob_gui_api::control_ids::VIEW_MORE;

#[derive(Default)]
pub(super) struct HeaderRow {
    /// The room beside the sidebar, read each frame.
    pub(super) width: f32,
    /// The menu and the header it hangs from.
    open: Option<(String, Dropped)>,
    was_open: bool,
}

/// The header named `key` of a view that takes the whole pane, but for the `inset` it draws beside it.
pub(super) fn draw(
    this: &Shell,
    key: &str,
    header: ViewHeader,
    inset: f32,
    cx: &Context<'_, Shell>,
) -> Div {
    header.draw(
        &this.launched.theme,
        this.header_row.width - inset,
        |entries| more(this, key, entries, cx),
    )
}

/// The menu button of the header named `key`, with the menu while it hangs there.
pub(super) fn more(
    this: &Shell,
    key: &str,
    entries: Vec<Entry>,
    cx: &Context<'_, Shell>,
) -> AnyElement {
    let shell = cx.weak_entity();
    let name = key.to_owned();
    let button = IconButton::new(
        "view-more",
        Lucide::Ellipsis,
        "More settings",
        &this.launched.theme,
    )
    .on_press(VIEW_MORE, move |_, window, cx| {
        shell
            .update(cx, |shell, cx| {
                shell
                    .header_row
                    .click((&name, &entries), &shell.launched.theme, window, cx);
            })
            .unwrap_or_default();
    });
    let pressed = cx.weak_entity();
    let menu = this
        .header_row
        .open
        .as_ref()
        .filter(|(open, _)| open == key)
        .map(|(_, menu)| menu.hanging(&this.launched.theme));
    div()
        .debug_selector(|| "view-more".to_owned())
        .relative()
        .flex_none()
        .flex()
        .flex_col()
        .items_end()
        .capture_any_mouse_down(move |_, _, cx| {
            let _gone = pressed.update(cx, |shell, _| shell.header_row.arm());
        })
        .child(button)
        .children(menu)
        .into_any_element()
}

/// Whether a header's menu hangs over what is under it.
pub(super) const fn menu_open(this: &Shell) -> bool {
    this.header_row.open.is_some()
}

impl HeaderRow {
    /// Before a press on the button, which the menu's own outside press would otherwise hide.
    const fn arm(&mut self) {
        self.was_open = self.open.is_some();
    }

    /// A second press on the button closes the menu its first one opened.
    fn click(
        &mut self,
        (key, entries): (&str, &[Entry]),
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<'_, Shell>,
    ) {
        if !std::mem::take(&mut self.was_open) {
            let menu = Dropped::open(entries, theme, window, cx, |shell, cx| {
                shell.header_row.open = None;
                cx.notify();
            });
            self.open = Some((key.to_owned(), menu));
        }
        cx.notify();
    }
}
