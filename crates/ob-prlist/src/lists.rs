use std::sync::Arc;

use serde_json::Value;

#[derive(Debug, Clone, Default)]
pub struct Lists {
    pub prs: Option<Arc<Value>>,
    pub reviews: Option<Arc<Value>>,
}

impl Lists {
    #[must_use]
    pub fn get(&self, kind: &str) -> Option<&Value> {
        match kind {
            "prs" => self.prs.as_deref(),
            "reviews" => self.reviews.as_deref(),
            _ => None,
        }
    }
}
