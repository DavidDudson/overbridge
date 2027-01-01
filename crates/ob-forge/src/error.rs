//! Why a forge command or read failed.

use std::fmt;

/// A failure whose text is what the user reads.
#[derive(Debug)]
pub enum ForgeError {
    /// The server's reply body.
    Decode(serde_json::Error),
    /// What the provider said.
    Failed(String),
    /// The forge cannot place a line comment, so trying it again cannot help.
    Unplaceable(String),
}

impl fmt::Display for ForgeError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Decode(why) => write!(out, "the server's reply is not a gh reply: {why}"),
            Self::Failed(why) | Self::Unplaceable(why) => out.write_str(why),
        }
    }
}

impl std::error::Error for ForgeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Decode(why) => Some(why),
            Self::Failed(_) | Self::Unplaceable(_) => None,
        }
    }
}
