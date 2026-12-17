//! `Bun.hash(text).toString(36)`: Bun's default hash (Zig's `std.hash.Wyhash`, seed 0) of the UTF-8 bytes, as base 36.
//!
//! `ghAccountStamp` in `src/value-cache.ts` names a `GH_TOKEN` account `token-<this>`, and the stamp is part of a key in the
//! `values.json` that TypeScript shares, so the text has to match.

const SECRET: [u64; 4] = [
    0xa076_1d64_78bd_642f,
    0xe703_7ed1_a0b4_28db,
    0x8ebc_6af0_9c88_c6e3,
    0x5899_65cc_7537_4cc3,
];

/// The 64x64 -> 128-bit product as (low, high).
fn mum(left: u64, right: u64) -> (u64, u64) {
    let product = u128::from(left).saturating_mul(u128::from(right));

    (
        u64::try_from(product & u128::from(u64::MAX)).unwrap_or_default(),
        u64::try_from(product >> 64).unwrap_or_default(),
    )
}

/// Wyhash's mixing step: the low and high halves of the product, xored.
fn mix(left: u64, right: u64) -> u64 {
    let (low, high) = mum(left, right);

    low ^ high
}

/// The little-endian u64 at `at`, zero-padded past the end.
fn word(bytes: &[u8], at: usize) -> u64 {
    let mut out = [0_u8; 8];

    for (slot, byte) in out.iter_mut().zip(bytes.iter().skip(at)) {
        *slot = *byte;
    }

    u64::from_le_bytes(out)
}

/// The low 32 bits of the word at `at`.
fn half(bytes: &[u8], at: usize) -> u64 {
    word(bytes, at) & 0xffff_ffff
}

/// Mixes the leading 48-byte blocks of a long input into `state`; the offset reached.
fn absorb_blocks(input: &[u8], state: &mut [u64; 3]) -> usize {
    let length = input.len();
    let mut at = 0;

    if length < 48 {
        return at;
    }
    while at.saturating_add(48) < length {
        for (lane, slot) in state.iter_mut().enumerate() {
            *slot = mix(
                word(input, at.saturating_add(lane.saturating_mul(16)))
                    ^ SECRET
                        .get(lane.saturating_add(1))
                        .copied()
                        .unwrap_or_default(),
                word(
                    input,
                    at.saturating_add(lane.saturating_mul(16)).saturating_add(8),
                ) ^ *slot,
            );
        }
        at = at.saturating_add(48);
    }
    state[0] ^= state[1] ^ state[2];

    at
}

/// Wyhash (final version 4) of `input` with seed 0.
#[must_use]
pub fn wyhash(input: &[u8]) -> u64 {
    let length = input.len();
    let start = mix(SECRET[0], SECRET[1]);
    let mut state = [start; 3];
    let (mut left, mut right);

    if length <= 16 {
        if length >= 4 {
            let end = length.saturating_sub(4);
            let quarter = (length >> 3) << 2;

            left = (half(input, 0) << 32) | half(input, quarter);
            right = (half(input, end) << 32) | half(input, end.saturating_sub(quarter));
        } else if length > 0 {
            let byte = |at: usize| u64::from(input.get(at).copied().unwrap_or(0));

            left = (byte(0) << 16) | (byte(length >> 1) << 8) | byte(length.saturating_sub(1));
            right = 0;
        } else {
            left = 0;
            right = 0;
        }
    } else {
        let mut at = absorb_blocks(input, &mut state);

        while at.saturating_add(16) < length {
            state[0] = mix(
                word(input, at) ^ SECRET[1],
                word(input, at.saturating_add(8)) ^ state[0],
            );
            at = at.saturating_add(16);
        }
        left = word(input, length.saturating_sub(16));
        right = word(input, length.saturating_sub(8));
    }

    left ^= SECRET[1];
    right ^= state[0];
    let (low, high) = mum(left, right);

    mix(
        low ^ SECRET[0] ^ u64::try_from(length).unwrap_or(u64::MAX),
        high ^ SECRET[1],
    )
}

/// `value.toString(36)`.
fn base36(mut value: u64) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";

    if value == 0 {
        return "0".to_owned();
    }
    let mut out = Vec::new();

    while value > 0 {
        out.push(
            DIGITS
                .get(usize::try_from(value % 36).unwrap_or(usize::MAX))
                .copied()
                .unwrap_or(b'0'),
        );
        value /= 36;
    }
    out.reverse();

    String::from_utf8(out).unwrap_or_default()
}

/// `Bun.hash(text).toString(36)`.
#[must_use]
pub fn token_hash(text: &str) -> String {
    base36(wyhash(text.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    /// What `Bun.hash(text).toString(36)` printed for each input, recorded with Bun: every length class of the algorithm
    /// (empty, under 4, under 16, the 16/17 edge, 32, 47 to 49 where the long round starts, longer) and UTF-8 text.
    const BUN: &[(&str, &str)] = &[
        ("", "27k1wwwhf13t"),
        ("a", "mcie3cqm6cz5"),
        ("ah", "2nlefstc7rnbi"),
        ("aho", "2uqe6hjfnlwyz"),
        ("ahov", "14fcmc756kp68"),
        ("ahovc", "1bqjdtqi8vxvs"),
        ("ahovcjq", "1mqd6crnevt8i"),
        ("ahovcjqx", "2iop9nk1kcble"),
        ("ahovcjqxelszgnu", "3lb7qihmxtlp4"),
        ("ahovcjqxelszgnub", "2c3a9v4qrxo7p"),
        ("ahovcjqxelszgnubi", "2tqrydeujz2xo"),
        ("ahovcjqxelszgnubipwdkryfmtahovc", "135wv12a9hylu"),
        ("ahovcjqxelszgnubipwdkryfmtahovcj", "3fz7yvb1q9zhj"),
        ("ahovcjqxelszgnubipwdkryfmtahovcjq", "30hh9z2gxwvur"),
        (
            "ahovcjqxelszgnubipwdkryfmtahovcjqxelszgnubipwdk",
            "14ilq6pc6j8su",
        ),
        (
            "ahovcjqxelszgnubipwdkryfmtahovcjqxelszgnubipwdkr",
            "3ju4kl6uqcl1j",
        ),
        (
            "ahovcjqxelszgnubipwdkryfmtahovcjqxelszgnubipwdkry",
            "10b8cpcvf51x6",
        ),
        (
            "ahovcjqxelszgnubipwdkryfmtahovcjqxelszgnubipwdkryfmtahovcjqxelsz",
            "bfd3hwjp0kav",
        ),
        (
            "ahovcjqxelszgnubipwdkryfmtahovcjqxelszgnubipwdkryfmtahovcjqxelszgnubipwdkryfmtahovcjqxelszgnubi",
            "3tc8qje4puvtw",
        ),
        (
            "ahovcjqxelszgnubipwdkryfmtahovcjqxelszgnubipwdkryfmtahovcjqxelszgnubipwdkryfmtahovcjqxelszgnubip",
            "218sc0k5d9q52",
        ),
        (
            "ahovcjqxelszgnubipwdkryfmtahovcjqxelszgnubipwdkryfmtahovcjqxelszgnubipwdkryfmtahovcjqxelszgnubipw",
            "1wmgzj20awgdq",
        ),
        ("é€😀", "1ugylxokj610h"),
    ];

    #[test]
    fn it_prints_what_bun_prints() {
        for (text, want) in BUN {
            assert_eq!(&token_hash(text), want, "{text:?}");
        }
    }
}
