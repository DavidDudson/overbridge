use std::str::FromStr;

pub struct Bytes(u64);
pub struct Name(String);

impl Bytes {
    pub fn plus(self, other: Self) -> Option<Self> {
        self.0.checked_add(other.0).map(Self)
    }
    pub fn is_zero(&self) -> bool {
        self.0 == 0
    }
    pub fn first(&self) -> char {
        'a'
    }
    pub(crate) fn raw(&self) -> u64 {
        self.0
    }
}

impl FromStr for Name {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        Ok(Self(s.to_owned()))
    }
}

// arch-allow(bare-primitive): free text shown to the user
pub fn banner(text: &str) -> String {
    text.to_owned()
}

fn private(n: u32) -> u32 {
    n
}

#[cfg(test)]
mod tests {
    pub fn helper(n: u64) -> u64 {
        n
    }
}
