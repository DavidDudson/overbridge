//! Which window system the browser's window will be placed on, read from the environment.

/// Why no adapter can place the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    MacOs,
    Wayland,
    NoDisplay,
}

impl Missing {
    /// The status line that says what happens instead.
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::MacOs => {
                "macOS has no window adapter yet; the browser opens as a window of its own"
            }
            Self::Wayland => {
                "this Wayland compositor has no adapter (Hyprland, sway and i3 have); the browser opens as a window of its own"
            }
            Self::NoDisplay => "no display is set; the browser cannot open",
        }
    }
}

/// The session the browser runs in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Session {
    Hyprland,
    Sway,
    I3,
    X11,
    Unsupported(Missing),
}

/// Read the session from `var` (an environment lookup). `macos` is true on macOS, where the variables mean nothing.
///
/// A compositor's own variable wins over `DISPLAY`, which every X server and `XWayland` sets.
#[must_use]
pub fn detect(var: &dyn Fn(&str) -> Option<String>, macos: bool) -> Session {
    let set = |name: &str| var(name).is_some_and(|value| !value.is_empty());

    if macos {
        Session::Unsupported(Missing::MacOs)
    } else if set("HYPRLAND_INSTANCE_SIGNATURE") {
        Session::Hyprland
    } else if set("SWAYSOCK") {
        Session::Sway
    } else if set("I3SOCK") {
        Session::I3
    } else if set("WAYLAND_DISPLAY") {
        Session::Unsupported(Missing::Wayland)
    } else if set("DISPLAY") {
        Session::X11
    } else {
        Session::Unsupported(Missing::NoDisplay)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case::hyprland(&[("HYPRLAND_INSTANCE_SIGNATURE", "abc"), ("WAYLAND_DISPLAY", "wayland-1"), ("DISPLAY", ":0")], false, Session::Hyprland)]
    #[case::sway(&[("SWAYSOCK", "/run/sway.sock"), ("WAYLAND_DISPLAY", "wayland-1")], false, Session::Sway)]
    #[case::i3_beats_display(&[("I3SOCK", "/run/i3.sock"), ("DISPLAY", ":0")], false, Session::I3)]
    #[case::plain_x11(&[("DISPLAY", ":0")], false, Session::X11)]
    #[case::other_wayland_with_xwayland(&[("WAYLAND_DISPLAY", "wayland-0"), ("DISPLAY", ":1")], false, Session::Unsupported(Missing::Wayland))]
    #[case::empty_values_do_not_count(&[("SWAYSOCK", ""), ("DISPLAY", "")], false, Session::Unsupported(Missing::NoDisplay))]
    #[case::nothing(&[], false, Session::Unsupported(Missing::NoDisplay))]
    #[case::macos_ignores_variables(&[("DISPLAY", ":0")], true, Session::Unsupported(Missing::MacOs))]
    fn the_session_follows_the_variables_set(
        #[case] vars: &[(&str, &str)],
        #[case] macos: bool,
        #[case] want: Session,
    ) {
        let lookup = |name: &str| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        };

        assert_eq!(detect(&lookup, macos), want);
    }

    #[test]
    fn every_missing_adapter_says_what_happens_instead() {
        assert_eq!(
            Missing::MacOs.text(),
            "macOS has no window adapter yet; the browser opens as a window of its own"
        );
        assert_eq!(
            Missing::NoDisplay.text(),
            "no display is set; the browser cannot open"
        );
        assert_eq!(
            Missing::Wayland
                .text()
                .starts_with("this Wayland compositor"),
            true
        );
    }
}
