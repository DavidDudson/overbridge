use std::str::FromStr;

pub struct Port(u16);

impl Port {
    pub fn new(raw: u16) -> Self {
        Self(raw)
    }
}

impl FromStr for Port {
    type Err = ();
    fn from_str(_: &str) -> Result<Self, ()> {
        Ok(Self(1))
    }
}

pub fn parse_port(s: &str) {}

pub fn to_text() {}

pub fn from_text() {}
