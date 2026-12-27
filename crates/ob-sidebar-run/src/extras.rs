//! What the poll adds around the list.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ob_sidebar::{
    DecorRecord, Decorated, Entry, Extras, HostError, Limits, decor_error, parse_limits, with_decor,
};
use serde_json::Value;

/// Card decorators from the root config, in order.
type Configured<'a> = dyn Fn() -> Vec<String> + 'a;
/// Each decorator's last record by id.
type Read<'a> = dyn FnMut(&[String]) -> BTreeMap<String, DecorRecord> + 'a;
type Reading<'a, T> = dyn FnMut() -> Result<Option<T>, HostError> + 'a;

pub struct Around<'a> {
    pub decorators: Box<Configured<'a>>,
    pub records: Box<Read<'a>>,
    pub working_hours: Box<Reading<'a, Value>>,
    pub errors: Box<Reading<'a, String>>,
}

impl std::fmt::Debug for Around<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Around").finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub struct RootExtras<'a> {
    limits: PathBuf,
    around: Around<'a>,
}

impl<'a> RootExtras<'a> {
    /// `limits` is `<meta>/limits.json`.
    #[must_use]
    pub const fn new(limits: PathBuf, around: Around<'a>) -> Self {
        Self { limits, around }
    }
}

/// Each decorator's last record by id, as obd's runs left them in `<meta>/decorators`.
#[must_use]
pub fn decorator_records(folder: &Path, ids: &[String]) -> BTreeMap<String, DecorRecord> {
    ids.iter()
        .filter_map(|id| {
            let bytes = std::fs::read(folder.join(format!("{id}.json"))).ok()?;

            Some((id.clone(), serde_json::from_slice(&bytes).ok()?))
        })
        .collect()
}

impl Extras<Value> for RootExtras<'_> {
    fn decorate(&mut self, list: &[Entry], _state: &Value) -> Result<Option<Decorated>, HostError> {
        let ids = (self.around.decorators)();

        if ids.is_empty() {
            return Ok(None);
        }

        let records = (self.around.records)(&ids);

        Ok(Some(Decorated {
            list: with_decor(list, &ids, &records),
            error: decor_error(&ids, &records),
        }))
    }

    fn limits(&mut self) -> Result<Option<Limits>, HostError> {
        Ok(std::fs::read_to_string(&self.limits)
            .ok()
            .and_then(|text| parse_limits(&text)))
    }

    fn working_hours(&mut self) -> Result<Option<Value>, HostError> {
        (self.around.working_hours)()
    }

    fn errors(&mut self) -> Result<Option<String>, HostError> {
        (self.around.errors)()
    }
}
