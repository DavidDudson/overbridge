pub mod inner {
    pub fn deep() {}
}

pub struct Wide;

impl Wide {
    pub fn open(&self) {}
    fn shut(&self) {}
    pub const N: u8 = 1;
}

pub fn free() {}

pub(crate) fn narrow() {}
