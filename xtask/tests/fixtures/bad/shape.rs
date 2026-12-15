use std::ops::{Deref, DerefMut};

pub struct Meters(u64);

impl Deref for Meters {
    type Target = u64;
    fn deref(&self) -> &u64 {
        &self.0
    }
}

impl DerefMut for Meters {
    fn deref_mut(&mut self) -> &mut u64 {
        &mut self.0
    }
}

impl Meters {
    pub fn bump(&mut self) {
        self.0 += 1;
    }
}

pub trait Big {
    fn a(&self);
    fn b(&self);
    fn c(&self);
    fn d(&self);
    fn e(&self);
    fn f(&self);
}

pub fn dynamic(_: &dyn Big) {}
