//! Viewport presets (mobile, tablet, laptop, half the screen, custom `WxH`), how one fits a pane, and the CDP requests that lay the page out at one. Pure.
//!
//! Idea after brijr/gui's viewport presets (Apache-2.0, <https://github.com/brijr/gui>); the numbers and the code here are overbridge's own.

use serde_json::json;

use crate::input::Request;

/// Reported to `navigator.maxTouchPoints`.
const TOUCH_POINTS: u8 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    /// The pane's own size.
    Fill,
    Laptop,
    Tablet,
    Mobile,
    /// Half the screen.
    Half,
    /// A size the user typed.
    Custom,
}

/// CSS pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Emulation {
    pub width: u32,
    pub height: u32,
    /// Touch: `<meta name=viewport>` applies and scrollbars overlay.
    pub mobile: bool,
}

/// So a typo cannot ask for a page the browser refuses.
pub const MAX_SIDE: u32 = 10_000;

impl Preset {
    /// In menu order.
    pub const ALL: [Self; 6] = [
        Self::Fill,
        Self::Laptop,
        Self::Tablet,
        Self::Mobile,
        Self::Half,
        Self::Custom,
    ];

    /// As the size menu shows it.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Fill => "Fill",
            Self::Laptop => "Laptop",
            Self::Tablet => "Tablet",
            Self::Mobile => "Mobile",
            Self::Half => "Half",
            Self::Custom => "Custom",
        }
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Fill => "fill",
            Self::Laptop => "laptop",
            Self::Tablet => "tablet",
            Self::Mobile => "mobile",
            Self::Half => "half",
            Self::Custom => "custom",
        }
    }

    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|preset| preset.name() == name)
    }

    /// `None` for [`Preset::Fill`], and for [`Preset::Half`] of an empty screen.
    #[must_use]
    pub fn emulation(self, screen: (u32, u32), custom: Emulation) -> Option<Emulation> {
        match self {
            Self::Fill => None,
            Self::Half => Emulation::half_of(screen),
            Self::Custom => Some(custom),
            Self::Laptop => Some(Emulation::new(1440, 900, false)),
            Self::Tablet => Some(Emulation::new(820, 1180, true)),
            Self::Mobile => Some(Emulation::new(390, 844, true)),
        }
    }
}

impl Emulation {
    #[must_use]
    pub const fn new(width: u32, height: u32, mobile: bool) -> Self {
        Self {
            width,
            height,
            mobile,
        }
    }

    #[must_use]
    pub const fn rotated(self) -> Self {
        Self {
            width: self.height,
            height: self.width,
            mobile: self.mobile,
        }
    }

    /// `WxH` such as `390x844`, each side 1 to [`MAX_SIDE`].
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let (width, height) = text.trim().split_once(['x', 'X', '×'])?;
        let side = |digits: &str| {
            let digits = digits.trim();

            if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }

            digits
                .parse::<u32>()
                .ok()
                .filter(|value| (1..=MAX_SIDE).contains(value))
        };

        Some(Self::new(side(width)?, side(height)?, false))
    }

    /// The painted size in `area`: shrunk to fit with its shape kept, never enlarged.
    #[must_use]
    pub fn fit(self, area: (u32, u32)) -> (u32, u32) {
        let (width, height) = (u64::from(self.width), u64::from(self.height));
        let (across, down) = (u64::from(area.0), u64::from(area.1));

        if width <= across && height <= down {
            return (self.width, self.height);
        }
        // the narrower ratio binds: across / width <= down / height
        let scaled = |side: u64, by: u64, of: u64| {
            side.saturating_mul(by)
                .checked_div(of)
                .and_then(|value| u32::try_from(value.max(1)).ok())
                .unwrap_or(1)
        };
        if across.saturating_mul(height) <= down.saturating_mul(width) {
            (area.0, scaled(height, across, width))
        } else {
            (scaled(width, down, height), area.1)
        }
    }

    /// The percentage a page painted `painted` wide is shown at; `None` at full size.
    #[must_use]
    pub fn shrunk_to(self, painted: u32) -> Option<u32> {
        (painted < self.width).then(|| {
            let percent = u64::from(painted)
                .saturating_mul(100)
                .saturating_add(u64::from(self.width / 2))
                .checked_div(u64::from(self.width))
                .unwrap_or(0);

            u32::try_from(percent.clamp(1, 99)).unwrap_or(99)
        })
    }

    /// Half the width, full height; `None` for an empty screen.
    #[must_use]
    pub fn half_of(screen: (u32, u32)) -> Option<Self> {
        let width = Self::half_width(screen.0);
        let height = screen.1.min(MAX_SIDE);

        (width > 0 && height > 0).then(|| Self::new(width, height, false))
    }

    const fn half_width(screen_width: u32) -> u32 {
        let half = screen_width / 2;

        if half > MAX_SIDE { MAX_SIDE } else { half }
    }

    /// The half's left edge, for the window the shell places.
    #[must_use]
    pub const fn half_left(side: Side, screen_width: u32) -> u32 {
        match side {
            Side::Left => 0,
            Side::Right => screen_width.saturating_sub(Self::half_width(screen_width)),
        }
    }

    /// `mobile` makes it a touch device.
    #[must_use]
    pub fn requests(self) -> [Request; 2] {
        [
            Request {
                method: "Emulation.setDeviceMetricsOverride",
                // a scale factor of 0 keeps the screen's own
                params: json!({
                    "width": self.width,
                    "height": self.height,
                    "deviceScaleFactor": 0,
                    "mobile": self.mobile,
                }),
            },
            Request {
                method: "Emulation.setTouchEmulationEnabled",
                params: if self.mobile {
                    json!({"enabled": true, "maxTouchPoints": TOUCH_POINTS})
                } else {
                    json!({"enabled": false})
                },
            },
        ]
    }
}

#[must_use]
pub fn clear_requests() -> [Request; 2] {
    [
        Request {
            method: "Emulation.clearDeviceMetricsOverride",
            params: json!({}),
        },
        Request {
            method: "Emulation.setTouchEmulationEnabled",
            params: json!({"enabled": false}),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case::fill(Preset::Fill, None)]
    #[case::laptop(Preset::Laptop, Some((1440, 900, false)))]
    #[case::tablet(Preset::Tablet, Some((820, 1180, true)))]
    #[case::mobile(Preset::Mobile, Some((390, 844, true)))]
    #[case::half(Preset::Half, Some((1280, 1440, false)))]
    #[case::custom(Preset::Custom, Some((1024, 768, false)))]
    fn presets_lay_out_at_their_size(
        #[case] preset: Preset,
        #[case] want: Option<(u32, u32, bool)>,
    ) {
        assert_eq!(
            preset
                .emulation((2560, 1440), Emulation::new(1024, 768, false))
                .map(|size| (size.width, size.height, size.mobile)),
            want
        );
    }

    #[test]
    fn a_preset_is_found_by_its_name() {
        assert_eq!(Preset::named("tablet"), Some(Preset::Tablet));
        assert_eq!(Preset::named("watch"), None);
    }

    #[rstest]
    #[case::fits((390, 844), (800, 900), (390, 844), None)]
    #[case::width_binds((1440, 900), (720, 900), (720, 450), Some(50))]
    #[case::height_binds((390, 844), (800, 422), (195, 422), Some(50))]
    #[case::barely((1440, 900), (1439, 900), (1439, 899), Some(99))]
    fn a_page_shrinks_to_the_pane_and_never_grows(
        #[case] page: (u32, u32),
        #[case] area: (u32, u32),
        #[case] painted: (u32, u32),
        #[case] percent: Option<u32>,
    ) {
        let size = Emulation::new(page.0, page.1, false);

        assert_eq!(
            (size.fit(area), size.shrunk_to(size.fit(area).0)),
            (painted, percent)
        );
    }

    #[test]
    fn rotating_swaps_the_sides_and_keeps_touch() {
        assert_eq!(
            Emulation::new(390, 844, true).rotated(),
            Emulation::new(844, 390, true)
        );
    }

    #[rstest]
    #[case::plain("390x844", Some((390, 844)))]
    #[case::spaced(" 1024 x 768 ", Some((1024, 768)))]
    #[case::times_sign("800×600", Some((800, 600)))]
    #[case::capital("800X600", Some((800, 600)))]
    #[case::max("10000x10000", Some((10_000, 10_000)))]
    #[case::too_big("10001x600", None)]
    #[case::zero("0x600", None)]
    #[case::negative("-5x600", None)]
    #[case::one_side("800", None)]
    #[case::three_sides("1x2x3", None)]
    #[case::words("widexhigh", None)]
    #[case::empty("x", None)]
    fn a_custom_size_is_two_bounded_sides(#[case] text: &str, #[case] want: Option<(u32, u32)>) {
        assert_eq!(
            Emulation::parse(text).map(|size| (size.width, size.height)),
            want
        );
    }

    #[rstest]
    #[case::even((1920, 1080), Some((960, 1080)))]
    #[case::odd((1921, 1080), Some((960, 1080)))]
    #[case::empty_width((1, 1080), None)]
    #[case::empty_height((1920, 0), None)]
    fn half_the_screen_is_half_its_width(
        #[case] screen: (u32, u32),
        #[case] want: Option<(u32, u32)>,
    ) {
        assert_eq!(
            Emulation::half_of(screen).map(|size| (size.width, size.height)),
            want
        );
    }

    #[test]
    fn the_right_half_starts_where_the_left_ends() {
        assert_eq!(Emulation::half_left(Side::Left, 1921), 0);
        assert_eq!(Emulation::half_left(Side::Right, 1921), 961);
        // a screen wider than MAX_SIDE: the half is clamped, so the right one still ends at the screen edge
        assert_eq!(Emulation::half_left(Side::Right, 30_000), 20_000);
    }

    #[test]
    fn emulating_overrides_the_metrics_and_the_touch() {
        let [metrics, touch] = Emulation::new(390, 844, true).requests();

        assert_eq!(metrics.method, "Emulation.setDeviceMetricsOverride");
        assert_eq!(
            metrics.params,
            json!({"width": 390, "height": 844, "deviceScaleFactor": 0, "mobile": true})
        );
        assert_eq!(touch.method, "Emulation.setTouchEmulationEnabled");
        assert_eq!(touch.params, json!({"enabled": true, "maxTouchPoints": 5}));
    }

    #[test]
    fn a_desktop_size_turns_touch_off() {
        let [_, touch] = Emulation::new(1440, 900, false).requests();

        assert_eq!(touch.params, json!({"enabled": false}));
    }

    #[test]
    fn clearing_returns_to_the_panes_size_with_a_mouse() {
        let [metrics, touch] = clear_requests();

        assert_eq!(metrics.method, "Emulation.clearDeviceMetricsOverride");
        assert_eq!(touch.params, json!({"enabled": false}));
    }
}
