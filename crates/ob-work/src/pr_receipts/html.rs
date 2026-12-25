//! The interactive artifact: one before/after slider for each changed still image, in a self-contained page.

/// One changed view, its images already data URIs.
#[derive(Debug)]
pub(super) struct Pair {
    pub title: String,
    pub before: String,
    pub after: String,
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn sextet(group: u32, shift: u32) -> char {
    usize::try_from((group >> shift) & 63)
        .ok()
        .and_then(|at| ALPHABET.get(at))
        .map_or('=', |byte| char::from(*byte))
}

fn base64(bytes: &[u8]) -> String {
    bytes
        .chunks(3)
        .flat_map(|chunk| {
            let byte = |at| u32::from(chunk.get(at).copied().unwrap_or_default());
            let group = (byte(0) << 16) | (byte(1) << 8) | byte(2);

            [
                sextet(group, 18),
                sextet(group, 12),
                if chunk.len() > 1 {
                    sextet(group, 6)
                } else {
                    '='
                },
                if chunk.len() > 2 {
                    sextet(group, 0)
                } else {
                    '='
                },
            ]
        })
        .collect()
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

    format!("data:{mime};base64,{}", base64(bytes))
}

pub(crate) fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn figure(pair: &Pair) -> String {
    let title = escaped(&pair.title);

    format!(
        r#"<figure><figcaption>{title}: before (left) / after (right)</figcaption><div class="cmp"><img src="{}" alt="{title} after"><img class="before" src="{}" alt="{title} before"><input type="range" min="0" max="100" value="50" aria-label="{title} comparison" oninput="this.parentNode.style.setProperty('--at',this.value+'%')"></div></figure>"#,
        pair.after, pair.before
    )
}

pub(super) fn page(pairs: &[Pair]) -> String {
    let figures = pairs.iter().map(figure).collect::<Vec<_>>().join("\n");

    format!(
        r#"<!doctype html>
<meta charset="utf-8">
<title>Before and after</title>
<style>body{{font-family:system-ui;margin:1rem}}figure{{margin:0 0 2rem}}.cmp{{position:relative;display:inline-block;max-width:100%;--at:50%}}.cmp img{{display:block;max-width:100%}}.cmp .before{{position:absolute;inset:0;width:100%;clip-path:inset(0 calc(100% - var(--at)) 0 0)}}.cmp input{{display:block;width:100%}}</style>
{figures}
"#
    )
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    #[rstest]
    #[case(b"", "")]
    #[case(b"f", "Zg==")]
    #[case(b"fo", "Zm8=")]
    #[case(b"foobar", "Zm9vYmFy")]
    fn encodes_base64(#[case] bytes: &[u8], #[case] encoded: &str) {
        assert_eq!(super::base64(bytes), encoded);
    }
}
