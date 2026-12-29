//! gpui-component's theme is derived from [`Theme`], the one source of colour, and the keys it binds are given back to the shell.

use std::rc::Rc;

use gpui::{App, KeyBinding, NoAction};
use gpui_component::ThemeConfig;
use ob_gui_api::metrics::{radius, text};
use ob_gui_api::{Theme, Token};
use serde_json::{Map, Value, json};

use crate::fonts;

/// One level under the component root.
pub(crate) const CONTEXT: &str = "Shell";

/// The component root makes it the rem size, so it stays at the size the panes are drawn at.
const FONT_SIZE: f32 = 16.0;

/// A key left out is derived by the library from these; the base colours it would otherwise take from its own palette
/// (background to `base.*`) are all named.
const COLORS: [(&str, Token); 46] = [
    ("background", Token::Deck),
    ("foreground", Token::Ink),
    ("border", Token::Line),
    ("input.border", Token::Edge),
    ("caret", Token::Signal),
    ("ring", Token::Focus),
    ("muted.background", Token::Deck),
    ("muted.foreground", Token::InkMuted),
    ("accent.background", Token::Hull),
    ("accent.foreground", Token::InkBright),
    ("selection.background", Token::Selected),
    ("primary.background", Token::Primary),
    ("primary.foreground", Token::PrimaryInk),
    ("secondary.background", Token::Deck),
    ("secondary.hover.background", Token::Hull),
    ("secondary.active.background", Token::Selected),
    ("secondary.foreground", Token::Ink),
    ("danger.background", Token::StatusFailed),
    ("danger.foreground", Token::Deck),
    ("warning.background", Token::StatusAttention),
    ("warning.foreground", Token::Deck),
    ("success.background", Token::StatusDone),
    ("success.foreground", Token::Deck),
    ("info.background", Token::StatusRunning),
    ("info.foreground", Token::Deck),
    ("link", Token::Focus),
    ("link.hover", Token::Focus),
    ("link.active", Token::Focus),
    ("list.background", Token::Deck),
    ("list.hover.background", Token::Hull),
    ("list.active.background", Token::Selected),
    ("list.active.border", Token::Focus),
    ("popover.background", Token::Deck),
    ("popover.foreground", Token::Ink),
    ("sidebar.background", Token::Deck),
    ("sidebar.accent.background", Token::Selected),
    ("title_bar.background", Token::Deck),
    ("status_bar.background", Token::Deck),
    ("base.red", Token::StatusFailed),
    ("base.green", Token::StatusDone),
    ("base.yellow", Token::StatusAttention),
    ("base.blue", Token::StatusRunning),
    ("base.magenta", Token::StageMerged),
    ("base.cyan", Token::Ansi(6)),
    ("switch.background", Token::Edge),
    ("switch.thumb.background", Token::PrimaryInk),
];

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

fn config(theme: &Theme) -> Result<ThemeConfig, serde_json::Error> {
    let text = |token| Value::String(hex(theme, token));
    let mut colors: Map<String, Value> = COLORS
        .iter()
        .map(|(key, token)| ((*key).to_owned(), text(*token)))
        .collect();
    let (scrim, alpha) = theme.scrim();
    colors.insert(
        "overlay".to_owned(),
        Value::String(format!("#{:06x}{alpha:02x}", scrim.hex())),
    );
    let syntax: Map<String, Value> = SYNTAX
        .iter()
        .map(|(key, token)| ((*key).to_owned(), json!({ "color": hex(theme, *token) })))
        .collect();

    serde_json::from_value(json!({
        "name": "Overbridge",
        "mode": if theme.is_light() { "light" } else { "dark" },
        "font.family": fonts::UI,
        "font.size": FONT_SIZE,
        "mono_font.family": fonts::MONO,
        "mono_font.size": text::CODE.size,
        "radius": radius::CONTROL,
        "radius.lg": radius::POPUP,
        "shadow": false,
        "colors": colors,
        "highlight": {
            "editor.background": hex(theme, Token::Deck),
            "editor.foreground": hex(theme, Token::Ink),
            "syntax": syntax,
        },
    }))
}

/// A binding with no context ranks with the deepest one, so only another with no context cancels these and lets them reach
/// the shell and its terminals.
fn released() -> [KeyBinding; 5] {
    [
        KeyBinding::new("tab", NoAction, Some(CONTEXT)),
        KeyBinding::new("shift-tab", NoAction, Some(CONTEXT)),
        KeyBinding::new("ctrl-c", NoAction, Some(CONTEXT)),
        KeyBinding::new("shift-f10", NoAction, None),
        KeyBinding::new("ctrl-shift-i", NoAction, None),
    ]
}

/// A theme it cannot read is reported and the one in use stays.
pub(crate) fn apply(theme: &Theme, cx: &mut App) {
    match config(theme) {
        Ok(config) => {
            let config = Rc::new(config);
            gpui_component::Theme::update(cx, |current| {
                current.apply_config(&config);
                // The library's ring is 3px at half opacity, `controls` draws its own, and `ToggleGroup` items take no per-widget switch.
                current.focus_ring = false;
            });
            // the library fades a plot's hover readout in; state changes draw at once
            gpui_base::Theme::global_mut(cx).plot = gpui_base::PlotTheme::new();
        }
        Err(error) => {
            log::warn!("component theme: {error}");
        }
    }
}

mod app {
    #![expect(
        clippy::derive_partial_eq_without_eq,
        reason = "the action macro derives PartialEq alone"
    )]
    gpui::actions!(overbridge, [Quit]);
}

/// macOS sends Cmd-Q to the app, and with no menu bar nothing else answers it.
fn bind_quit(cx: &mut App) {
    cx.on_action(|_: &app::Quit, cx| cx.quit());
    cx.bind_keys([KeyBinding::new("cmd-q", app::Quit, None)]);
}

/// Call once, before the window opens.
pub(crate) fn init(theme: &Theme, cx: &mut App) {
    // At startup the library looks for its default mono family by also resolving a family no machine has, which GPUI warns about.
    // A theme that already names the bundled faces is not probed.
    let mut library = gpui_component::Theme::default();
    library.font_family = fonts::UI.into();
    library.mono_font_family = fonts::MONO.into();
    cx.set_global(library);
    gpui_component::init(cx);
    cx.bind_keys(released());
    if cfg!(target_os = "macos") {
        bind_quit(cx);
    }
    apply(theme, cx);
}

#[cfg(test)]
mod tests {
    use gpui::{KeyContext, Keymap, Keystroke};
    use pretty_assertions::assert_eq;

    use super::*;

    mod library {
        #![expect(
            clippy::derive_partial_eq_without_eq,
            reason = "the action macro derives PartialEq alone"
        )]
        gpui::actions!(kit_test, [Library]);
    }
    use library::Library;

    #[test]
    fn the_mode_follows_the_ground_of_the_theme() {
        let modes = ["darcula", "daylight", "contrast"].map(|name| {
            let theme = Theme::builtin(name).expect("a built-in");
            serde_json::to_value(config(&theme).expect("a config"))
                .expect("a value")
                .get("mode")
                .cloned()
        });

        assert_eq!(
            modes,
            ["dark", "light", "dark"].map(|mode| Some(Value::String(mode.to_owned())))
        );
    }

    #[test]
    fn the_config_takes_its_colours_from_the_theme() {
        let mut theme = Theme::darcula();
        theme.set_named("primary", "#102030").expect("a colour");

        let value = serde_json::to_value(config(&theme).expect("a config")).expect("json");

        for (pointer, colour) in [
            ("/colors/background", "#2b2b2b"),
            ("/colors/primary.background", "#102030"),
            ("/colors/ring", "#589df6"),
            ("/colors/accent.background", "#2e4257"),
            ("/colors/overlay", "#1e1f20c0"),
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
