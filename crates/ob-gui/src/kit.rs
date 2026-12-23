//! gpui-component inside the window: its theme is derived from [`Theme`], the one source of colour, and the keys it
//! binds are given back to the shell.

use std::io::Write as _;
use std::rc::Rc;

use gpui::{App, KeyBinding, NoAction};
use gpui_component::ThemeConfig;
use ob_gui_api::{Theme, Token};
use serde_json::{Map, Value, json};

use crate::fonts;

/// The key context of the shell, one level under the component root.
pub(crate) const CONTEXT: &str = "Shell";

/// The window's text size. The component root makes it the rem size, so it stays at the size the panes are drawn at.
const FONT_SIZE: f32 = 16.0;
const MONO_FONT_SIZE: f32 = 13.0;
/// How opaque the veil behind a dialog is, as the two hex digits after a colour.
const OVERLAY_ALPHA: &str = "80";

/// Each theme key of the library and the token it takes. A key left out here is derived by the library from these; the
/// base colours it would otherwise take from its own palette (background to `base.*`) are all named.
const COLORS: [(&str, Token); 46] = [
    ("background", Token::Background),
    ("foreground", Token::Foreground),
    ("border", Token::Border),
    ("input.border", Token::Border),
    ("caret", Token::Foreground),
    ("ring", Token::Accent),
    ("muted.background", Token::Muted),
    ("muted.foreground", Token::MutedForeground),
    ("accent.background", Token::PanelHover),
    ("accent.foreground", Token::Foreground),
    ("selection.background", Token::Selection),
    ("primary.background", Token::Accent),
    ("primary.foreground", Token::AccentForeground),
    ("secondary.background", Token::Panel),
    ("secondary.hover.background", Token::PanelHover),
    ("secondary.active.background", Token::PanelActive),
    ("secondary.foreground", Token::Foreground),
    ("danger.background", Token::Danger),
    ("danger.foreground", Token::AccentForeground),
    ("warning.background", Token::Warning),
    ("warning.foreground", Token::Background),
    ("success.background", Token::Success),
    ("success.foreground", Token::Background),
    ("info.background", Token::Info),
    ("info.foreground", Token::Background),
    ("link", Token::Link),
    ("link.hover", Token::Link),
    ("link.active", Token::Link),
    ("list.background", Token::Background),
    ("list.hover.background", Token::PanelHover),
    ("list.active.background", Token::PanelActive),
    ("list.active.border", Token::Accent),
    ("popover.background", Token::Background),
    ("popover.foreground", Token::Foreground),
    ("sidebar.background", Token::Background),
    ("sidebar.accent.background", Token::PanelActive),
    ("title_bar.background", Token::Background),
    ("status_bar.background", Token::Background),
    ("base.red", Token::Danger),
    ("base.green", Token::Success),
    ("base.yellow", Token::Warning),
    ("base.blue", Token::Info),
    ("base.magenta", Token::SyntaxConstant),
    ("base.cyan", Token::Ansi(6)),
    ("switch.background", Token::Panel),
    ("switch.thumb.background", Token::Foreground),
];

/// The syntax colours of the library's editor and Markdown.
const SYNTAX: [(&str, Token); 8] = [
    ("keyword", Token::SyntaxKeyword),
    ("string", Token::SyntaxString),
    ("number", Token::SyntaxNumber),
    ("comment", Token::SyntaxComment),
    ("function", Token::SyntaxFunction),
    ("type", Token::SyntaxType),
    ("constant", Token::SyntaxConstant),
    ("attribute", Token::SyntaxAttribute),
];

fn hex(theme: &Theme, token: Token) -> String {
    format!("#{:06x}", theme.color(token).hex())
}

/// The library's theme file for `theme`.
fn config(theme: &Theme) -> Result<ThemeConfig, serde_json::Error> {
    let text = |token| Value::String(hex(theme, token));
    let mut colors: Map<String, Value> = COLORS
        .iter()
        .map(|(key, token)| ((*key).to_owned(), text(*token)))
        .collect();
    colors.insert(
        "overlay".to_owned(),
        Value::String(format!("{}{OVERLAY_ALPHA}", hex(theme, Token::Background))),
    );
    let syntax: Map<String, Value> = SYNTAX
        .iter()
        .map(|(key, token)| ((*key).to_owned(), json!({ "color": hex(theme, *token) })))
        .collect();

    serde_json::from_value(json!({
        "name": "Overbridge",
        "mode": "dark",
        "font.family": fonts::UI,
        "font.size": FONT_SIZE,
        "mono_font.family": fonts::MONO,
        "mono_font.size": MONO_FONT_SIZE,
        "radius": 3,
        "radius.lg": 4,
        "shadow": false,
        "colors": colors,
        "highlight": {
            "editor.background": hex(theme, Token::Background),
            "editor.foreground": hex(theme, Token::Foreground),
            "syntax": syntax,
        },
    }))
}

/// The library's global keys, cancelled so they reach the shell and its terminals. A binding with no context ranks with
/// the deepest one, so only another with no context cancels it.
fn released() -> [KeyBinding; 5] {
    [
        KeyBinding::new("tab", NoAction, Some(CONTEXT)),
        KeyBinding::new("shift-tab", NoAction, Some(CONTEXT)),
        KeyBinding::new("ctrl-c", NoAction, Some(CONTEXT)),
        KeyBinding::new("shift-f10", NoAction, None),
        KeyBinding::new("ctrl-shift-i", NoAction, None),
    ]
}

/// Draws the library's widgets with `theme`. A theme it cannot read is reported and the one in use stays.
pub(crate) fn apply(theme: &Theme, cx: &mut App) {
    match config(theme) {
        Ok(config) => {
            let config = Rc::new(config);
            gpui_component::Theme::update(cx, |current| current.apply_config(&config));
        }
        Err(error) => {
            writeln!(std::io::stderr(), "ob-gui: component theme: {error}").unwrap_or_default();
        }
    }
}

/// Starts the library. Call once, before the window opens.
pub(crate) fn init(theme: &Theme, cx: &mut App) {
    gpui_component::init(cx);
    cx.bind_keys(released());
    apply(theme, cx);
}

#[cfg(test)]
mod tests {
    use gpui::{KeyContext, Keymap, Keystroke};
    use pretty_assertions::assert_eq;

    use super::*;

    /// Stands for whatever the library binds.
    mod library {
        #![expect(
            clippy::derive_partial_eq_without_eq,
            reason = "the action macro derives PartialEq alone"
        )]
        gpui::actions!(kit_test, [Library]);
    }
    use library::Library;

    #[test]
    fn the_config_takes_its_colours_from_the_theme() {
        let mut theme = Theme::darcula();
        theme.set_named("accent", "#102030").expect("a colour");

        let value = serde_json::to_value(config(&theme).expect("a config")).expect("json");

        for (pointer, colour) in [
            ("/colors/background", "#2b2b2b"),
            ("/colors/primary.background", "#102030"),
            ("/colors/ring", "#102030"),
            ("/colors/overlay", "#2b2b2b80"),
            ("/highlight/syntax/keyword/color", "#cc7832ff"),
        ] {
            assert_eq!(
                value.pointer(pointer).and_then(Value::as_str),
                Some(colour),
                "{pointer}"
            );
        }
    }

    #[test]
    fn every_key_is_one_the_library_reads() {
        let value =
            serde_json::to_value(config(&Theme::darcula()).expect("a config")).expect("json");

        for key in COLORS.iter().map(|(key, _)| *key).chain(["overlay"]) {
            assert!(
                value["colors"][key].is_string(),
                "the library has no colour key {key}"
            );
        }
        for (key, _) in SYNTAX {
            assert!(
                value["highlight"]["syntax"][key]["color"].is_string(),
                "the library has no syntax key {key}"
            );
        }
    }

    #[test]
    fn the_library_keys_reach_the_shell_and_its_terminals() {
        // As the library binds them: two under its root, two everywhere.
        let mut keymap = Keymap::new(vec![
            KeyBinding::new("tab", Library, Some("Root")),
            KeyBinding::new("shift-tab", Library, Some("Root")),
            KeyBinding::new("ctrl-c", Library, Some("Root")),
            KeyBinding::new("shift-f10", Library, None),
            KeyBinding::new("ctrl-shift-i", Library, None),
        ]);
        keymap.add_bindings(released());
        let matched = |key: &'static str, contexts: &[&str]| {
            let stack: Vec<KeyContext> = contexts
                .iter()
                .map(|name| KeyContext::parse(name).expect("a context"))
                .collect();
            let key = Keystroke::parse(key).expect("a key");

            keymap.bindings_for_input(&[key], &stack).0.len()
        };

        for key in ["tab", "shift-tab", "ctrl-c", "shift-f10", "ctrl-shift-i"] {
            assert_eq!(matched(key, &["Root", CONTEXT]), 0, "{key} in the shell");
            assert_eq!(
                matched(key, &["Root", CONTEXT, "Terminal"]),
                0,
                "{key} in a terminal"
            );
        }
        assert_eq!(matched("tab", &["Root"]), 1, "a dialog keeps its Tab");
    }
}
