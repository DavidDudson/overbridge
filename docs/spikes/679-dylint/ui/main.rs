//! Cases for the prototype lints.

use std::convert::TryFrom;
use std::str::FromStr;

type Id = u64;

pub struct Percent(u8);

impl TryFrom<u8> for Percent {
    type Error = ();
    fn try_from(raw: u8) -> Result<Self, ()> {
        if raw <= 100 { Ok(Self(raw)) } else { Err(()) }
    }
}

impl Percent {
    pub fn new(raw: u8) -> Self { Self(raw) }          // PUB_INVARIANT_CTOR + PRIMITIVE_IN_PUB_API
    pub fn get(&self) -> u8 { self.0 }                  // PRIMITIVE_IN_PUB_API
}

pub struct Name(String);

impl FromStr for Name {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, ()> { Ok(Self(s.to_owned())) }
}

impl Name {
    pub fn from_raw(s: String) -> Self { Self(s) }      // both, with String
}

pub fn through_alias(id: Id) -> Id { id }               // alias to u64
pub fn through_generic(ids: Vec<Option<u32>>) {}        // generic argument
pub fn through_bound(x: impl Into<u64>) {}              // bound only
pub fn through_ref(s: &str) {}                          // str behind a reference
pub fn clean(p: Percent) -> Percent { p }               // no finding
fn private(x: u32) {}                                   // not exported: no finding

fn main() { let _ = (Percent::new(1).get(), Name::from_raw(String::new()), through_alias(1), clean(Percent(1))); through_generic(vec![]); through_bound(1u8); through_ref(""); private(0); }
