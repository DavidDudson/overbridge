//! The interactive artifact: each changed still beside its baseline, with swipe, fade and changed-pixel highlighting.
//! One self-contained page of HTML and CSS, with no script.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

const PAGE: &str = include_str!("screenshot_diff.html");
/// The column width when the new picture's own cannot be read.
const DEFAULT_WIDTH: u32 = 1280;

/// One changed view, its pictures as read from disk.
#[derive(Debug)]
pub(super) struct Pair<'doc> {
    /// Which section this is: titles need not be unique.
    pub at: usize,
    pub title: &'doc str,
    pub before: Vec<u8>,
    pub after: Vec<u8>,
}

/// `bytes` of an image as a `data:` URI, by its magic number.
pub(crate) fn data_uri(bytes: &[u8]) -> String {
    let mime = match bytes.first() {
        Some(b'<') => "image/svg+xml",
        Some(0x89) => "image/png",
        Some(0xff) => "image/jpeg",
        Some(b'G') => "image/gif",
        _ => "image/webp",
    };

    format!("data:{mime};base64,{}", STANDARD.encode(bytes))
}

pub(crate) fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The width and height a PNG's header states.
fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let header = bytes.strip_prefix(b"\x89PNG\r\n\x1a\n")?.get(8..16)?;
    let (width, height) = header.split_at_checked(4)?;

    Some((
        u32::from_be_bytes(width.try_into().ok()?),
        u32::from_be_bytes(height.try_into().ok()?),
    ))
}

fn sheet(pair: &Pair<'_>) -> String {
    let title = escaped(pair.title);
    let (before, after) = (data_uri(&pair.before), data_uri(&pair.after));
    let size = png_size(&pair.after);
    let width = size.map_or(DEFAULT_WIDTH, |(width, _)| width);
    // Pictures of different sizes do not line up, so the subtraction would paint nearly everything.
    let diff = if size.is_some() && size == png_size(&pair.before) {
        format!(r#"<div class="diff" style="background-image:url({before}),url({after})"></div>"#)
    } else {
        String::new()
    };
    let note = if diff.is_empty() {
        " (no highlight: the pictures are not PNGs of one size)"
    } else {
        ""
    };

    format!(
        r#"<h2>{title}{note}</h2>
<section class="sheet" style="--w:{width}px">
  <h3>Baseline</h3><h3>New</h3>
  <div class="shot base"><img alt="{title}, baseline" src="{before}"></div>
  <div class="shot new"><img alt="{title}, new" src="{after}">{diff}</div>
  <div class="rule"></div>
  <input class="slide" type="range" min="0" max="100" step="any" value="50" aria-label="{title}: move between baseline and new">
</section>"#
    )
}

pub(super) fn page(pairs: &[Pair<'_>]) -> String {
    let sheets = pairs.iter().map(sheet).collect::<Vec<_>>().join("\n");

    PAGE.replace("{{SHEETS}}", &sheets)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::{Pair, page};

    fn png(width: u8) -> Vec<u8> {
        [
            b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".as_slice(),
            &[0, 0, 0, width, 0, 0, 0, 2],
        ]
        .concat()
    }

    #[test]
    fn a_data_uri_is_padded_standard_base64() {
        assert_eq!(
            super::data_uri(b"Gf\xff\xfe"),
            "data:image/gif;base64,R2b//g=="
        );
    }

    #[rstest]
    #[case::same_size(png(3), 1)]
    #[case::other_size(png(4), 0)]
    #[case::not_a_png(b"GIF89a".to_vec(), 0)]
    fn highlights_only_pictures_of_one_size(#[case] before: Vec<u8>, #[case] layers: usize) {
        let made = page(&[Pair {
            at: 0,
            title: "Menu <1>",
            before,
            after: png(3),
        }]);

        assert_eq!(made.matches(r#"class="diff""#).count(), layers);
        assert!(made.contains(r#"<section class="sheet" style="--w:3px">"#));
        assert!(made.contains("Menu &lt;1&gt;"));
    }
}
