#![allow(clippy::indexing_slicing, reason = "demo")]

use anyhow::Context;

pub fn read(path: &str) -> Result<String, String> {
    assert!(!path.is_empty());
    Ok(path.to_owned())
}

pub fn boxed() -> Result<(), Box<dyn std::error::Error>> {
    Ok(())
}

pub trait Port {
    fn probe(&self) -> impl Future<Output = Result<u8, &'static str>>;
}

pub struct Thing;

impl Thing {
    #[expect(clippy::unwrap_used, reason = "demo")]
    pub fn load(&self) -> anyhow::Result<u8> {
        Ok(1)
    }
}

#[cfg_attr(not(test), allow(clippy::expect_used, reason = "demo"))]
pub fn wrapped() {}

use {anyhow::Result as Res};
