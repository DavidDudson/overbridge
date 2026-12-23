//! Colours: the theme's answer to what the terminal names symbolically.

use ob_gui_api::{Theme, Token};
use ob_terminal::Paint;

/// First palette index of the 6x6x6 colour cube.
const FIRST_CUBE: u8 = 16;
/// First palette index of the grey ramp.
const FIRST_GREY: u8 = 232;
/// Channel values of the cube's six steps.
const CUBE_LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
/// Grey level of the ramp's first step, and the distance between steps.
const GREY_START: u8 = 8;
const GREY_STEP: u8 = 10;

/// The colours a terminal pane draws with, as `0xRRGGBB`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    /// Text colour.
    pub foreground: u32,
    /// Background colour.
    pub background: u32,
    /// Cursor colour.
    pub cursor: u32,
    /// Selection background.
    pub selection: u32,
    /// The 16 ANSI colours.
    pub ansi: [u32; 16],
}

impl From<&Theme> for Palette {
    fn from(theme: &Theme) -> Self {
        let hex = |token| theme.color(token).hex();

        Self {
            foreground: hex(Token::TerminalForeground),
            background: hex(Token::TerminalBackground),
            cursor: hex(Token::TerminalCursor),
            selection: hex(Token::TerminalSelection),
            ansi: std::array::from_fn(|index| {
                hex(Token::Ansi(u8::try_from(index).unwrap_or_default()))
            }),
        }
    }
}

impl Default for Palette {
    fn default() -> Self {
        Self::from(&Theme::darcula())
    }
}

const fn pack(red: u8, green: u8, blue: u8) -> u32 {
    u32::from_be_bytes([0, red, green, blue])
}

impl Palette {
    /// The colour a terminal paint stands for.
    #[must_use]
    pub fn resolve(&self, paint: Paint) -> u32 {
        match paint {
            Paint::Foreground => self.foreground,
            Paint::Background => self.background,
            Paint::Rgb { red, green, blue } => pack(red, green, blue),
            Paint::Indexed(index) => self.indexed(index),
        }
    }

    /// The colour at a palette index, as the program asks for it (a colour query).
    #[must_use]
    pub fn resolve_index(&self, index: usize) -> u32 {
        u8::try_from(index).map_or(self.foreground, |index| self.indexed(index))
    }

    fn indexed(&self, index: u8) -> u32 {
        if index < FIRST_CUBE {
            return self
                .ansi
                .get(usize::from(index))
                .copied()
                .unwrap_or(self.foreground);
        }
        if index < FIRST_GREY {
            let offset = index.saturating_sub(FIRST_CUBE);
            let level = |step: u8| {
                CUBE_LEVELS
                    .get(usize::from(step))
                    .copied()
                    .unwrap_or_default()
            };
            return pack(
                level(offset / 36),
                level((offset / 6) % 6),
                level(offset % 6),
            );
        }
        let grey =
            GREY_START.saturating_add(index.saturating_sub(FIRST_GREY).saturating_mul(GREY_STEP));
        pack(grey, grey, grey)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn paints_resolve_to_literal_colours() {
        let palette = Palette::default();
        let cases = [
            (Paint::Foreground, 0x00a9_b7c6),
            (Paint::Background, 0x002b_2b2b),
            (Paint::Indexed(1), 0x00e0_605d),
            (Paint::Indexed(15), 0x00ff_ffff),
            (Paint::Indexed(16), 0x0000_0000),
            (Paint::Indexed(21), 0x0000_00ff),
            (Paint::Indexed(196), 0x00ff_0000),
            (Paint::Indexed(231), 0x00ff_ffff),
            (Paint::Indexed(232), 0x0008_0808),
            (Paint::Indexed(255), 0x00ee_eeee),
            (
                Paint::Rgb {
                    red: 1,
                    green: 2,
                    blue: 3,
                },
                0x0001_0203,
            ),
        ];
        for (paint, expected) in cases {
            assert_eq!(palette.resolve(paint), expected, "{paint:?}");
        }
    }

    #[test]
    fn a_theme_override_reaches_the_terminal() -> Result<(), ob_gui_api::ThemeError> {
        let mut theme = Theme::darcula();
        theme.set_named("ansi_1", "#102030")?;
        theme.set_named("terminal_background", "#405060")?;
        let palette = Palette::from(&theme);

        assert_eq!(
            (palette.resolve(Paint::Indexed(1)), palette.background),
            (0x0010_2030, 0x0040_5060)
        );

        Ok(())
    }
}
