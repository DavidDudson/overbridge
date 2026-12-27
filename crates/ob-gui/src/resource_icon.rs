//! The one icon and colour of each machine resource.

use gpui::{Div, ParentElement as _, SharedString, Styled as _, div, px, rgb};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::metrics::{size, space};
use ob_gui_api::{Resource, Theme};

use crate::lucide::Lucide;

const fn lucide(resource: Resource) -> Lucide {
    match resource {
        Resource::Cpu => Lucide::Cpu,
        Resource::Gpu => Lucide::Gpu,
        Resource::Memory => Lucide::MemoryStick,
    }
}

pub(crate) fn resource_icon(resource: Resource, theme: &Theme) -> Icon {
    Icon::new(lucide(resource))
        .with_size(px(f32::from(size::ICON)))
        .text_color(rgb(theme.color(resource.token()).hex()))
}

/// `text` behind the icon of `resource`; text alone where it names none.
pub(crate) fn resource_label(
    resource: Option<Resource>,
    text: impl Into<SharedString>,
    theme: &Theme,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S4)))
        .children(resource.map(|resource| resource_icon(resource, theme)))
        .child(text.into())
}
