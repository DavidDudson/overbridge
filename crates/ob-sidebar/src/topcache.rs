//! A workspace's top cache file, checked.

use ob_view::cache_shape::top_cache_fault;
use serde_json::Value;

use crate::assemble::TopCache;

/// What reading a workspace's cache file gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileText {
    /// There is no file: a workspace that has not been refreshed yet.
    Missing,
    /// The file could not be read, and why.
    Unreadable(String),
    /// The file's text.
    Text(String),
}

/// The cache file, checked: a missing file is the empty cache; an unreadable or misshapen one is the empty cache plus why, for that workspace's card.
#[must_use]
pub fn read_top_cache(file: &FileText) -> (TopCache, Option<String>) {
    let empty = |fault: Option<String>| (TopCache::default(), fault);
    let text = match file {
        FileText::Missing => return empty(None),
        FileText::Unreadable(why) => return empty(Some(format!("top cache: {why}"))),
        FileText::Text(text) => text,
    };
    let raw: Value = match serde_json::from_str(text) {
        Ok(raw) => raw,
        Err(why) => return empty(Some(format!("top cache: {why}"))),
    };

    if let Some(fault) = top_cache_fault(&raw) {
        return empty(Some(format!("top cache: {fault}")));
    }

    serde_json::from_value(raw).map_or_else(
        |why| empty(Some(format!("top cache: {why}"))),
        |cache| (cache, None),
    )
}
