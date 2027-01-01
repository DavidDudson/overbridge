//! One line of `<meta>/clicks/clicks.jsonl`: a control the GUI ran. It holds no label or other text of the screen.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

open_enum!(ClickInput {
    Mouse => "mouse",
    Keyboard => "keyboard",
});

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ClickRecord {
    /// Epoch ms.
    pub at: u64,
    pub id: String,
    pub screen: String,
    pub input: ClickInput,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
