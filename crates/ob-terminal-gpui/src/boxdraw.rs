//! Box-drawing characters painted as quads, so lines meet at cell edges whatever font the glyphs fall back to.

/// Arm weights of a character: left, right, up, down; 0 none, 1 light, 2 heavy.
type Arms = [u8; 4];

/// A quad inside a cell: left, top, width, height in pixels from the cell's corner.
pub(crate) type Quad = (f32, f32, f32, f32);

/// The arms of a light or heavy box-drawing character (U+2500 to U+257F, less the double and dashed-diagonal forms),
/// or none when the font should draw it.
#[must_use]
pub(crate) fn arms(ch: char) -> Option<Arms> {
    // The order of U+2500..=U+254B: each entry is [left, right, up, down].
    const BLOCK: [Arms; 76] = [
        [1, 1, 0, 0],
        [2, 2, 0, 0],
        [0, 0, 1, 1],
        [0, 0, 2, 2],
        [1, 1, 0, 0],
        [2, 2, 0, 0],
        [0, 0, 1, 1],
        [0, 0, 2, 2],
        [1, 1, 0, 0],
        [2, 2, 0, 0],
        [0, 0, 1, 1],
        [0, 0, 2, 2],
        [0, 1, 0, 1],
        [0, 2, 0, 1],
        [0, 1, 0, 2],
        [0, 2, 0, 2],
        [1, 0, 0, 1],
        [2, 0, 0, 1],
        [1, 0, 0, 2],
        [2, 0, 0, 2],
        [0, 1, 1, 0],
        [0, 2, 1, 0],
        [0, 1, 2, 0],
        [0, 2, 2, 0],
        [1, 0, 1, 0],
        [2, 0, 1, 0],
        [1, 0, 2, 0],
        [2, 0, 2, 0],
        [0, 1, 1, 1],
        [0, 2, 1, 1],
        [0, 1, 2, 1],
        [0, 1, 1, 2],
        [0, 1, 2, 2],
        [0, 2, 2, 1],
        [0, 2, 1, 2],
        [0, 2, 2, 2],
        [1, 0, 1, 1],
        [2, 0, 1, 1],
        [1, 0, 2, 1],
        [1, 0, 1, 2],
        [1, 0, 2, 2],
        [2, 0, 2, 1],
        [2, 0, 1, 2],
        [2, 0, 2, 2],
        [1, 1, 0, 1],
        [2, 1, 0, 1],
        [1, 2, 0, 1],
        [2, 2, 0, 1],
        [1, 1, 0, 2],
        [2, 1, 0, 2],
        [1, 2, 0, 2],
        [2, 2, 0, 2],
        [1, 1, 1, 0],
        [2, 1, 1, 0],
        [1, 2, 1, 0],
        [2, 2, 1, 0],
        [1, 1, 2, 0],
        [2, 1, 2, 0],
        [1, 2, 2, 0],
        [2, 2, 2, 0],
        [1, 1, 1, 1],
        [2, 1, 1, 1],
        [1, 2, 1, 1],
        [2, 2, 1, 1],
        [1, 1, 2, 1],
        [1, 1, 1, 2],
        [1, 1, 2, 2],
        [2, 1, 2, 1],
        [1, 2, 2, 1],
        [2, 1, 1, 2],
        [1, 2, 1, 2],
        [2, 2, 2, 1],
        [2, 2, 1, 2],
        [2, 1, 2, 2],
        [1, 2, 2, 2],
        [2, 2, 2, 2],
    ];
    let code = u32::from(ch);
    match code {
        0x2500..=0x254B => BLOCK
            .get(usize::try_from(code.checked_sub(0x2500)?).ok()?)
            .copied(),
        0x256D => Some([0, 1, 0, 1]),
        0x256E => Some([1, 0, 0, 1]),
        0x256F => Some([1, 0, 1, 0]),
        0x2570 => Some([0, 1, 1, 0]),
        0x2574 => Some([1, 0, 0, 0]),
        0x2575 => Some([0, 0, 1, 0]),
        0x2576 => Some([0, 1, 0, 0]),
        0x2577 => Some([0, 0, 0, 1]),
        0x2578 => Some([2, 0, 0, 0]),
        0x2579 => Some([0, 0, 2, 0]),
        0x257A => Some([0, 2, 0, 0]),
        0x257B => Some([0, 0, 0, 2]),
        _ => None,
    }
}

/// The quads of a character with `arms` in a cell of `width` by `height`; a light stroke is `light` thick, a heavy one
/// twice that. Each arm runs from the cell edge to past the middle by half the thickest stroke, so joints are solid.
#[must_use]
pub(crate) fn quads(arms: Arms, (width, height): (f32, f32), light: f32) -> Vec<Quad> {
    let thick = |weight: u8| light * f32::from(weight);
    let reach = thick(arms.into_iter().max().unwrap_or(0)) / 2.0;
    let (middle_x, middle_y) = (width / 2.0, height / 2.0);
    let [left, right, up, down] = arms;
    let mut quads = Vec::new();
    if left > 0 {
        quads.push((
            0.0,
            middle_y - thick(left) / 2.0,
            middle_x + reach,
            thick(left),
        ));
    }
    if right > 0 {
        quads.push((
            middle_x - reach,
            middle_y - thick(right) / 2.0,
            width - middle_x + reach,
            thick(right),
        ));
    }
    if up > 0 {
        quads.push((middle_x - thick(up) / 2.0, 0.0, thick(up), middle_y + reach));
    }
    if down > 0 {
        quads.push((
            middle_x - thick(down) / 2.0,
            middle_y - reach,
            thick(down),
            height - middle_y + reach,
        ));
    }
    quads
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{arms, quads};

    #[test]
    fn characters_map_to_their_arms() {
        let cases = [
            ('─', Some([1, 1, 0, 0])),
            ('┃', Some([0, 0, 2, 2])),
            ('┌', Some([0, 1, 0, 1])),
            ('╭', Some([0, 1, 0, 1])),
            ('┫', Some([2, 0, 2, 2])),
            ('╋', Some([2, 2, 2, 2])),
            ('╺', Some([0, 2, 0, 0])),
            ('╱', None),
            ('═', None),
            ('a', None),
        ];
        for (ch, expect) in cases {
            assert_eq!(arms(ch), expect, "{ch}");
        }
    }

    #[test]
    fn a_corner_meets_its_arms_in_the_middle() {
        assert_eq!(
            quads([0, 1, 0, 1], (8.0, 16.0), 2.0),
            vec![(3.0, 7.0, 5.0, 2.0), (3.0, 7.0, 2.0, 9.0)]
        );
    }
}
