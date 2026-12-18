//! A finding's id: the same reviewer, place and text always give the same one, so recording a finding twice stores it once.

/// FNV-1a over UTF-16 units, 32 bits, as 8 hex digits (`fnv` in `src/review-record.ts`).
fn fnv(units: impl Iterator<Item = u16>) -> String {
    let mut hash: u32 = 0x811c_9dc5;

    for unit in units {
        hash ^= u32::from(unit);
        hash = hash.wrapping_mul(0x0100_0193);
    }

    format!("{hash:08x}")
}

/// `b-` and the hash of the reviewer and place, then four digits of the hash of the first 240 units of the text.
pub(crate) fn bot_id(source: &str, reviewer: &str, file: &str, line: &str, text: &str) -> String {
    let place = format!("{source}:{reviewer}\0bot\0{file}\0{line}");
    let words = "t\0x\0"
        .encode_utf16()
        .chain(text.encode_utf16().take(240))
        .chain("\u{0}0".encode_utf16());
    let tail = fnv(words);

    format!(
        "b-{}{}",
        fnv(place.encode_utf16()),
        tail.get(..4).unwrap_or_default()
    )
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_hash_is_fnv_1a() {
        assert_eq!(fnv("".encode_utf16()), "811c9dc5");
        assert_eq!(fnv("a".encode_utf16()), "e40c292c");
    }
}
