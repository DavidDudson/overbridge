//! The canned reply and the table of them a scenario serves.

use std::collections::BTreeMap;

/// One canned reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    /// The HTTP status.
    pub status: u16,
    /// The JSON body.
    pub body: String,
}

/// The replies of a scenario by request path.
pub type Table = BTreeMap<String, Reply>;
