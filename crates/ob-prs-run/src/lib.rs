//! The PR actions `top menu` offers for each linked PR.

use serde_json::Value;

mod offers;

pub use offers::menu_prs;

/// The held PR list of the named kind.
pub type ListFetch = fn(&str) -> Option<Value>;
