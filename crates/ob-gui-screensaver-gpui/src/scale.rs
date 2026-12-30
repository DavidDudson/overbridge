//! One art pixel is a square of whole device pixels, scaled on the CPU: GPUI samples linearly, so scaling there blurs.

use ob_gui_screensaver::Image;

/// The size the art was designed at.
const DESIGN: (u32, u32) = (640, 360);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Grid {
    /// Device pixels per art pixel, along each side.
    pub(crate) times: u32,
    /// Art pixels that cover the surface.
    pub(crate) size: (u32, u32),
}

/// The largest whole scale the design fits at, and the art pixels that then cover all of `device`.
pub(crate) fn grid((width, height): (u32, u32)) -> Grid {
    let times = width
        .checked_div(DESIGN.0)
        .min(height.checked_div(DESIGN.1))
        .unwrap_or(1)
        .max(1);
    Grid {
        times,
        size: (width.div_ceil(times), height.div_ceil(times)),
    }
}

/// BGRA bytes of `image` with every pixel repeated `times` each way, as GPUI takes them, its painted pixels
/// `alpha` opaque.
pub(crate) fn upscale(image: &Image, times: u32, alpha: u8) -> Vec<u8> {
    let repeat = usize::try_from(times).unwrap_or(1);
    let across = usize::try_from(image.width()).unwrap_or(0).max(1);
    let mut rgba = image.rgba();
    let pixels: Vec<[u8; 4]> = std::iter::from_fn(|| {
        let (red, green, blue, painted) =
            (rgba.next()?, rgba.next()?, rgba.next()?, rgba.next()?);
        Some([blue, green, red, painted.min(alpha)])
    })
    .collect();
    let row = across.saturating_mul(repeat).saturating_mul(4);
    let mut bytes = Vec::with_capacity(
        pixels
            .len()
            .saturating_mul(4)
            .saturating_mul(repeat)
            .saturating_mul(repeat),
    );
    // a frame makes these, so each scaled row is written once and copied whole
    for line in pixels.chunks(across) {
        let from = bytes.len();
        for pixel in line {
            for _ in 0..repeat {
                bytes.extend_from_slice(pixel);
            }
        }
        for _ in 1..repeat {
            bytes.extend_from_within(from..from.saturating_add(row));
        }
    }
    bytes
}

#[cfg(test)]
mod tests {
    use ob_gui_screensaver::palette::Colour;
    use ob_gui_screensaver::{Area, Image, Surface as _};
    use pretty_assertions::assert_eq;

    use super::{Grid, grid, upscale};

    #[test]
    fn scales_by_whole_pixels_and_covers_the_surface() {
        let surfaces = [(1920, 1080), (3440, 1440), (1367, 769), (300, 200)];

        assert_eq!(
            surfaces.map(grid),
            [
                (3, (640, 360)),
                (4, (860, 360)),
                (2, (684, 385)),
                (1, (300, 200)),
            ]
            .map(|(times, size)| Grid { times, size })
        );
    }

    #[test]
    fn repeats_each_pixel_swaps_red_and_blue_and_fades_what_is_painted() {
        let mut image = Image::new(2, 1);
        let dot = Area {
            left: 0,
            top: 0,
            width: 1,
            height: 1,
        };
        image.rect(dot, Colour(0x0011_2233).into());

        let line = [
            [0x33, 0x22, 0x11, 0x88],
            [0x33, 0x22, 0x11, 0x88],
            [0; 4],
            [0; 4],
        ]
        .concat();
        assert_eq!(upscale(&image, 2, 0x88), [line.clone(), line].concat());
    }
}
