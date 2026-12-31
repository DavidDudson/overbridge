use crate::client::GhError;

/// Why a cached read failed, with nothing held to serve instead.
#[derive(Debug, Clone, thiserror::Error)]
pub enum ReadError {
    /// The request failed, or the rate gate held it back.
    #[error(transparent)]
    GitHub(#[from] GhError),
    /// A reply that cannot be used, or a load that never finished.
    #[error("{0}")]
    Failed(String),
}

impl From<String> for ReadError {
    fn from(text: String) -> Self {
        Self::Failed(text)
    }
}
