//! The design's random numbers, the same every time.

/// The minimal standard generator.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Seed(pub(crate) u64);

impl Seed {
    const MODULUS: u32 = u32::MAX / 2;

    /// Any number seeds it: the state is never the zero it would stick on.
    pub(crate) fn new(seed: u64) -> Self {
        let span = u64::from(Self::MODULUS).saturating_sub(1);
        Self(seed.checked_rem(span).unwrap_or(0).saturating_add(1))
    }

    /// From 0 up to 1.
    pub(crate) fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(16_807)
            .checked_rem(u64::from(Self::MODULUS))
            .unwrap_or(1);
        f64::from(u32::try_from(self.0).unwrap_or(0)) / f64::from(Self::MODULUS)
    }

    pub(crate) fn between(&mut self, low: f64, high: f64) -> f64 {
        low + self.next() * (high - low)
    }
}
