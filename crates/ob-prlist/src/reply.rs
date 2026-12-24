#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestReply {
    /// HTTP status; a conditional read answers 304.
    pub status: u16,
    /// Names are lowercased.
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl RestReply {
    /// Case-insensitive.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}
