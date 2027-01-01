//! What the Armada screen shows of the picked armada's work.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArmadaPanel {
    /// The dependencies between the items.
    #[default]
    Diagram,
    List,
}

impl ArmadaPanel {
    #[must_use]
    pub const fn other(self) -> Self {
        match self {
            Self::Diagram => Self::List,
            Self::List => Self::Diagram,
        }
    }
}
