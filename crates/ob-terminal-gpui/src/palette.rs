//! Colours: the theme's answer to what the terminal names symbolically.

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

impl Default for Palette {
    fn default() -> Self {
        Self {
            foreground: 0x00d4_d4d4,
            background: 0x001e_1e1e,
            cursor: 0x00d4_d4d4,
            selection: 0x0026_4f78,
            ansi: [
                0x0000_0000,
                0x00cd_3131,
                0x000d_bc79,
                0x00e5_e510,
                0x0024_72c8,
                0x00bc_3fbc,
                0x0011_a8cd,
                0x00e5_e5e5,
                0x0066_6666,
                0x00f1_4c4c,
                0x0023_d18b,
                0x00f5_f543,
                0x003b_8eea,
                0x00d6_70d6,
                0x0029_b8db,
                0x00ff_ffff,
            ],
        }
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
            (Paint::Foreground, 0x00d4_d4d4),
            (Paint::Background, 0x001e_1e1e),
            (Paint::Indexed(1), 0x00cd_3131),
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
}
