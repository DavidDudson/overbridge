//! The fonts the window ships. A Nix-wrapped binary sees no fontconfig and no system fonts, and GPUI's own default
//! (`.SystemUIFont`, `monospace`) names nothing there, so no text drew. The window registers these two faces and names them
//! everywhere it sets a family.

use std::borrow::Cow;

use gpui::TextSystem;

/// The family of the window's text.
pub(crate) const UI: &str = "Inter";
/// The family of the terminal and diff panes.
pub(crate) const MONO: &str = "Fira Mono";

const FACES: [&[u8]; 2] = [
    include_bytes!("../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../assets/fonts/FiraMono-Medium.ttf"),
];

/// Registers the faces and checks each family resolves; the error names the family that did not.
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
