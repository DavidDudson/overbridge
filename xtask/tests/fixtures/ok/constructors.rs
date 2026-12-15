use std::str::FromStr;

pub struct Port(u16);

impl Port {
    pub fn get(&self) -> bool {
        self.0 > 0
    }
}

impl FromStr for Port {
    type Err = ();
    fn from_str(_: &str) -> Result<Self, ()> {
        Ok(Self(1))
    }
}

pub struct Plain;

impl Plain {
    pub fn new() -> Self {
        Self
    }
}

pub fn render() {}
