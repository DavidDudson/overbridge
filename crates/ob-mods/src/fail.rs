/// A message for the user; the command exits 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Fail(pub(crate) String);

impl Fail {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }

    pub(crate) fn io(err: &std::io::Error) -> Self {
        Self(err.to_string())
    }
}

pub(crate) type Res<Ok> = Result<Ok, Fail>;
