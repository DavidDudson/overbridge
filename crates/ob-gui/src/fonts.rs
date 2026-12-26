//! A Nix-wrapped binary sees no fontconfig and no system fonts, and GPUI's default families (`.SystemUIFont`, `monospace`) name
//! nothing there, so the window registers its own faces and names them wherever it sets a family.

use std::borrow::Cow;

use gpui::{FontWeight, Styled, TextSystem, px};
use ob_gui_api::metrics::{Family, TextStyle};

pub(crate) const UI: &str = "IBM Plex Sans";
/// The terminal and diff panes.
pub(crate) const MONO: &str = "Fira Code";

const FACES: [&[u8]; 6] = [
    include_bytes!("../assets/fonts/IBMPlexSans-Regular.ttf"),
    include_bytes!("../assets/fonts/IBMPlexSans-Medium.ttf"),
    include_bytes!("../assets/fonts/IBMPlexSans-SemiBold.ttf"),
    include_bytes!("../assets/fonts/FiraCode-Regular.ttf"),
    include_bytes!("../assets/fonts/FiraCode-Medium.ttf"),
    include_bytes!("../assets/fonts/FiraCode-SemiBold.ttf"),
];

pub(crate) trait Typeset: Styled + Sized {
    fn typeset(self, style: TextStyle) -> Self {
        let family = match style.family {
            Family::Ui => UI,
            Family::Mono => MONO,
        };
        self.font_family(family)
            .text_size(px(f32::from(style.size)))
            .line_height(px(f32::from(style.line_height)))
            .font_weight(FontWeight(f32::from(style.weight)))
    }
}

impl<T: Styled> Typeset for T {}

/// The error names the family that did not resolve.
pub(crate) fn install(system: &TextSystem) -> Result<(), String> {
    system
        .add_fonts(FACES.iter().map(|face| Cow::Borrowed(*face)).collect())
        .map_err(|error| format!("cannot register the bundled fonts: {error}"))?;
    let names = system.all_font_names();
    for family in [UI, MONO] {
        if !names.iter().any(|name| name == family) {
            return Err(format!(
                "font {family} did not load; the window cannot draw text"
            ));
        }
    }

    Ok(())
}
