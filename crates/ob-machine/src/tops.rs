//! The held top data the passes rank workspaces by.

use std::collections::BTreeMap;
use std::fmt::Debug;
use std::sync::Arc;

use serde_json::Value;

/// A workspace with no entry has no known class.
pub trait TopData: Debug + Sync {
    fn top(&self, ws: &str) -> Option<Arc<Value>>;
}

impl TopData for BTreeMap<String, Arc<Value>> {
    fn top(&self, ws: &str) -> Option<Arc<Value>> {
        self.get(ws).cloned()
    }
}
