//! The drawing of a local check: the icon of its kind over the line of its scope, tinted by its result.

use gpui::{
    AnyElement, Div, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px, rgb, svg,
};
use ob_gui_api::{Theme, Token};
use ob_gui_views::{CheckIcon, CheckKind, CheckScope};

use crate::overlays::tooltip;

macro_rules! asset {
    ($file:literal) => {
        (
            concat!("check/", $file, ".svg"),
            include_bytes!(concat!("../assets/check/", $file, ".svg")).as_slice(),
        )
    };
}

type Drawing = (&'static str, &'static [u8]);

const fn kind(kind: CheckKind) -> Drawing {
    match kind {
        CheckKind::Test => asset!("test"),
        CheckKind::Lint => asset!("lint"),
        CheckKind::Typecheck => asset!("typecheck"),
        CheckKind::Format => asset!("format"),
        CheckKind::Build => asset!("build"),
        CheckKind::Other => asset!("other"),
        CheckKind::Changed => asset!("changed"),
        CheckKind::GraphBuild => asset!("graph-build"),
        CheckKind::PreCommit => asset!("pre-commit"),
        CheckKind::Assertions => asset!("assertions"),
        CheckKind::Refused => asset!("refused"),
    }
}

/// A scope nobody knows has no line.
const fn line(scope: CheckScope) -> Option<Drawing> {
    match scope {
        CheckScope::Full => Some(asset!("scope-full")),
        CheckScope::Partial => Some(asset!("scope-partial")),
        CheckScope::Single => Some(asset!("scope-single")),
        CheckScope::Unknown => None,
    }
}

pub(crate) const KINDS: [CheckKind; 11] = [
    CheckKind::Test,
    CheckKind::Lint,
    CheckKind::Typecheck,
    CheckKind::Format,
    CheckKind::Build,
    CheckKind::Other,
    CheckKind::Changed,
    CheckKind::GraphBuild,
    CheckKind::PreCommit,
    CheckKind::Assertions,
    CheckKind::Refused,
];

const SCOPES: [CheckScope; 3] = [CheckScope::Full, CheckScope::Partial, CheckScope::Single];

pub(crate) fn drawings() -> impl Iterator<Item = Drawing> {
    KINDS
        .into_iter()
        .map(kind)
        .chain(SCOPES.into_iter().filter_map(line))
}

/// The two layers of `icon` in `token` on a square of `edge` pixels, with nothing on hover.
pub(crate) fn drawn(icon: CheckIcon, edge: u16, token: Token, theme: &Theme) -> Div {
    let colour = rgb(theme.color(token).hex());
    let edge = px(f32::from(edge));
    let layer = move |(path, _): Drawing| {
        svg()
            .path(path)
            .absolute()
            .top_0()
            .left_0()
            .size(edge)
            .text_color(colour)
    };

    div()
        .relative()
        .flex_none()
        .size(edge)
        .child(layer(kind(icon.kind)))
        .children(line(icon.scope).map(layer))
}

/// The icon of `command` in the `token` of its result. Words on hover say what it shows.
pub(crate) fn check_icon(command: &str, edge: u16, token: Token, theme: &Theme) -> AnyElement {
    hovered(
        CheckIcon::of(command, crate::providers::PROVIDERS.vocabulary()),
        edge,
        token,
        theme,
    )
}

/// [`check_icon`] for an icon already read from its command.
pub(crate) fn hovered(icon: CheckIcon, edge: u16, token: Token, theme: &Theme) -> AnyElement {
    let words = SharedString::from(icon.words());
    let drawing = drawn(icon, edge, token, theme);
    let theme = theme.clone();

    drawing
        .id("check-icon")
        .tooltip(move |window, cx| tooltip::hovered(words.clone(), theme.clone(), window, cx))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::icon::Assets;
    use gpui::AssetSource as _;

    #[test]
    fn every_check_drawing_is_served_as_a_single_ink_drawing() {
        for (path, _) in drawings() {
            let bytes = Assets.load(path).expect("never fails").expect(path);
            let svg = std::str::from_utf8(&bytes).expect(path);

            assert!(svg.contains(r#"stroke="currentColor""#), "{path}");
            assert!(!svg.contains('#'), "{path} carries a colour of its own");
        }
    }
}
