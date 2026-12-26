use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is an independent filter of the calls view"
)]
pub struct CallRow {
    pub id: String,
    pub ws: String,
    pub tool: String,
    pub label: Option<String>,
    #[serde(deserialize_with = "crate::whole::whole")]
    pub at: i64,
    #[serde(default, deserialize_with = "crate::whole::optional")]
    pub ms: Option<i64>,
    #[serde(default, deserialize_with = "crate::whole::optional")]
    pub chars: Option<i64>,
    pub failed: bool,
    pub slow: bool,
    pub retried: bool,
    pub large: bool,
}
