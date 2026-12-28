//! What a host call of the sidebar can fail with.

/// What a host call failed with, one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostError(pub String);
