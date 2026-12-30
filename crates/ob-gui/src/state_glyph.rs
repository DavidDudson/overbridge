//! The ship and engineering drawings of the states and indicators. Each has its own silhouette, so a state never depends on its
//! colour or on motion. Only the ones for a machine at work move.

use gpui::{App, Hsla, IntoElement, RenderOnce, Styled as _, Window, px, svg};
use ob_gui_api::metrics::size;

use crate::glyph_motion;

pub(crate) type Frame = (&'static str, &'static [u8]);

macro_rules! frame {
    ($file:expr) => {{
        const BYTES: &[u8] = include_bytes!(concat!("../assets/state/", $file, ".svg"));
        (concat!("state/", $file, ".svg"), BYTES)
    }};
}

macro_rules! still {
    ($file:literal) => {
        &[frame!($file)]
    };
}

macro_rules! moving {
    ($file:literal) => {
        &[
            frame!(concat!($file, "-0")),
            frame!(concat!($file, "-1")),
            frame!(concat!($file, "-2")),
            frame!(concat!($file, "-3")),
        ]
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Glyph {
    Wheel,
    Horn,
    Blueprint,
    Lever,
    Wrench,
    Anchor,
    Gear,
    Spanners,
    Sail,
    Torch,
    Gauge,
    Propeller,
    Crew,
    Palm,
    Crate,
    Stack,
    Bollards,
    Porthole,
    Snowflake,
    Lifebuoy,
    SignalFlag,
    Logbook,
    Caliper,
    ShipBell,
}

impl Glyph {
    pub(crate) const ALL: [Self; 24] = [
        Self::Wheel,
        Self::Horn,
        Self::Blueprint,
        Self::Lever,
        Self::Wrench,
        Self::Anchor,
        Self::Gear,
        Self::Spanners,
        Self::Sail,
        Self::Torch,
        Self::Gauge,
        Self::Propeller,
        Self::Crew,
        Self::Palm,
        Self::Crate,
        Self::Stack,
        Self::Bollards,
        Self::Porthole,
        Self::Snowflake,
        Self::Lifebuoy,
        Self::SignalFlag,
        Self::Logbook,
        Self::Caliper,
        Self::ShipBell,
    ];

    /// The first frame is the drawing at rest.
    pub(crate) const fn frames(self) -> &'static [Frame] {
        match self {
            Self::Wheel => still!("wheel"),
            Self::Horn => still!("horn"),
            Self::Blueprint => still!("blueprint"),
            Self::Lever => still!("lever"),
            Self::Wrench => still!("wrench"),
            Self::Anchor => still!("anchor"),
            Self::Gear => still!("gear"),
            Self::Spanners => still!("spanners"),
            Self::Sail => still!("sail"),
            Self::Torch => moving!("torch"),
            Self::Gauge => moving!("gauge"),
            Self::Propeller => moving!("propeller"),
            Self::Crew => still!("crew"),
            Self::Palm => still!("palm"),
            Self::Crate => still!("crate"),
            Self::Stack => still!("stack"),
            Self::Bollards => still!("bollards"),
            Self::Porthole => still!("porthole"),
            Self::Snowflake => still!("snowflake"),
            Self::Lifebuoy => still!("lifebuoy"),
            Self::SignalFlag => still!("signal-flag"),
            Self::Logbook => still!("logbook"),
            Self::Caliper => still!("caliper"),
            Self::ShipBell => still!("ship-bell"),
        }
    }

    pub(crate) fn rest(self) -> &'static str {
        self.path(0)
    }

    fn path(self, frame: usize) -> &'static str {
        let frames = self.frames();
        frames
            .get(frame.checked_rem(frames.len()).unwrap_or(0))
            .map_or("", |(path, _)| *path)
    }
}

#[derive(IntoElement)]
pub(crate) struct StateGlyph {
    glyph: Glyph,
    colour: Hsla,
    side: u16,
}

impl StateGlyph {
    pub(crate) fn new(glyph: Glyph, colour: impl Into<Hsla>) -> Self {
        Self {
            glyph,
            colour: colour.into(),
            side: size::ICON,
        }
    }

    pub(crate) const fn sized(self, side: u16) -> Self {
        Self { side, ..self }
    }
}

impl RenderOnce for StateGlyph {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let frame = if self.glyph.frames().len() > 1 {
            glyph_motion::frame(window, cx)
        } else {
            0
        };
        svg()
            .path(self.glyph.path(frame))
            .flex_none()
            .size(px(f32::from(self.side)))
            .text_color(self.colour)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn no_two_glyphs_share_a_silhouette_at_rest() {
        let drawings: HashSet<&[u8]> = Glyph::ALL
            .iter()
            .filter_map(|glyph| glyph.frames().first())
            .map(|(_, bytes)| *bytes)
            .collect();

        assert_eq!(drawings.len(), 24);
    }

    #[test]
    fn only_the_machines_at_work_move() {
        let moving: Vec<Glyph> = Glyph::ALL
            .into_iter()
            .filter(|glyph| glyph.frames().len() > 1)
            .collect();

        assert_eq!(moving, [Glyph::Torch, Glyph::Gauge, Glyph::Propeller]);
    }

    #[test]
    fn a_moving_glyph_steps_through_its_frames_and_wraps() {
        let paths = [0, 1, 4].map(|frame| Glyph::Torch.path(frame));

        assert_eq!(
            paths,
            [
                "state/torch-0.svg",
                "state/torch-1.svg",
                "state/torch-0.svg"
            ]
        );
    }
}
