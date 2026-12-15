pub fn size(bytes: u64) -> String {
    bytes.to_string()
}

pub struct Meter;

impl Meter {
    pub fn name(&self) -> &str {
        ""
    }
}

pub trait Port {
    fn poll(&self, wait: std::time::Duration) -> Option<usize>;
}
