/// Lowercase hex, two digits a byte.
#[must_use]
pub fn hex<'bytes>(bytes: impl IntoIterator<Item = &'bytes u8>) -> String {
    bytes
        .into_iter()
        .flat_map(|byte| [byte >> 4, byte & 0x0f])
        .filter_map(|nibble| char::from_digit(u32::from(nibble), 16))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_two_lowercase_digits_a_byte() {
        assert_eq!(hex(&[0x00, 0x0a, 0x9f, 0xff]), "000a9fff");
    }
}
