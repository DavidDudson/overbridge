use std::ops::Add;

pub struct Meters(u64);

impl Add for Meters {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self(self.0 + rhs.0)
    }
}

impl Meters {
    pub fn with_more(self, n: u64) -> Self {
        Self(self.0 + n)
    }
    pub fn peek(&self) -> u64 {
        self.0
    }
}

pub trait Small {
    fn a(&self);
    fn b(&self);
    fn c(&self);
    fn d(&self);
    fn e(&self);
    fn defaulted(&self) {}
    fn also_defaulted(&self) {}
}

pub fn generic<T: Small>(t: &T) {
    t.a();
}

// arch-allow(dyn-in-core): a plugin list at the shell boundary
pub fn boxed(_: &dyn Small) {}

#[cfg(test)]
mod tests {
    pub struct Counter(u8);
    impl Counter {
        pub fn bump(&mut self) {
            self.0 += 1;
        }
    }
}
