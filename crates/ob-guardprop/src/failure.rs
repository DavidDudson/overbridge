//! A message to print, as the command words it.

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failure {
    pub(crate) text: String,
    /// git or the scratch files failed before there was an answer, so another try may differ.
    pub(crate) unfinished: bool,
}

impl Failure {
    pub(crate) fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            unfinished: false,
        }
    }

    pub(crate) fn unfinished(text: impl Into<String>) -> Self {
        Self {
            unfinished: true,
            ..Self::new(text)
        }
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(&self.text)
    }
}
