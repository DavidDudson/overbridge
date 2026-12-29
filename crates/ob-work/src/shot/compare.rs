//! The region in which two PNG pictures differ.

use std::io::Cursor;

/// Past this a picture is refused: a small file can claim a huge canvas.
const MAX_PIXELS: u64 = 64 * 1024 * 1024;

pub(super) struct Picture {
    width: u32,
    height: u32,
    pixels: Vec<[u8; 4]>,
}

impl Picture {
    pub(super) fn decode(bytes: &[u8]) -> Result<Self, String> {
        let mut decoder = png::Decoder::new(Cursor::new(bytes));
        decoder.set_transformations(
            png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
        );
        let mut reader = decoder.read_info().map_err(|why| why.to_string())?;
        let (width, height) = reader.info().size();

        within_limit(width, height)?;
        let size = reader
            .output_buffer_size()
            .ok_or_else(|| "too large a picture".to_owned())?;
        let mut buffer = vec![0; size];
        let frame = reader
            .next_frame(&mut buffer)
            .map_err(|why| why.to_string())?;
        let data = buffer.get(..frame.buffer_size()).unwrap_or_default();
        let pixels = match frame.color_type {
            png::ColorType::Rgba => data.as_chunks::<4>().0.to_vec(),
            png::ColorType::GrayscaleAlpha => data
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&[grey, alpha]| [grey, grey, grey, alpha])
                .collect(),
            png::ColorType::Rgb | png::ColorType::Grayscale | png::ColorType::Indexed => {
                return Err("its pixel format is not supported".to_owned());
            }
        };

        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    fn at(&self, col: u32, row: u32) -> Option<[u8; 4]> {
        if col >= self.width {
            return None;
        }
        let index = u64::from(row)
            .saturating_mul(u64::from(self.width))
            .saturating_add(u64::from(col));

        usize::try_from(index)
            .ok()
            .and_then(|index| self.pixels.get(index))
            .copied()
    }
}

fn within_limit(width: u32, height: u32) -> Result<(), String> {
    if u64::from(width).saturating_mul(u64::from(height)) > MAX_PIXELS {
        return Err(format!("{width}x{height} is too large a picture"));
    }

    Ok(())
}

/// The box around every changed pixel.
#[derive(Debug, Clone, Copy)]
struct Region {
    left: u32,
    top: u32,
    right: u32,
    bottom: u32,
    pixels: u64,
}

impl Region {
    fn with(self, col: u32, row: u32) -> Self {
        Self {
            left: self.left.min(col),
            top: self.top.min(row),
            right: self.right.max(col),
            bottom: self.bottom.max(row),
            pixels: self.pixels.saturating_add(1),
        }
    }
}

/// `identical`, or the changed region; a pixel only one picture has counts as changed.
pub(super) fn report(before: &Picture, after: &Picture) -> Result<String, String> {
    let width = before.width.max(after.width);
    let height = before.height.max(after.height);
    within_limit(width, height)?;
    let region = (0..height)
        .flat_map(|row| (0..width).map(move |col| (col, row)))
        .filter(|&(col, row)| before.at(col, row) != after.at(col, row))
        .fold(None::<Region>, |found, (col, row)| {
            let start = Region {
                left: col,
                top: row,
                right: col,
                bottom: row,
                pixels: 0,
            };

            Some(found.unwrap_or(start).with(col, row))
        });
    let sizes = ((before.width, before.height), (after.width, after.height));
    let resized = (sizes.0 != sizes.1).then(|| {
        format!(
            "\nsize: {}x{} -> {}x{}",
            before.width, before.height, after.width, after.height
        )
    });

    Ok(match region {
        None if resized.is_none() => "identical".to_owned(),
        None => format!("differ: 0 pixels{}", resized.unwrap_or_default()),
        Some(found) => format!(
            "differ: {} pixels in {}x{}+{}+{}{}",
            found.pixels,
            found.right.saturating_sub(found.left).saturating_add(1),
            found.bottom.saturating_sub(found.top).saturating_add(1),
            found.left,
            found.top,
            resized.unwrap_or_default()
        ),
    })
}
