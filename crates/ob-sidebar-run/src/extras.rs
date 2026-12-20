//! What the poll adds around the list (`Extras` of `gather`; `readLimits`, `decorateReader`, `configuredWorkingHours` and the error hint of `src/sidebar.ts`).

use std::collections::BTreeMap;
use std::path::PathBuf;

use ob_sidebar::{
    Claim, DecorRecord, Decorated, Entry, Extras, HostError, InputRow, Limits, decor_error,
    decor_input, parse_limits, with_decor,
};
use serde_json::Value;

/// The decorators the root config names for the workspace cards, in order; none when none is configured.
type Configured<'a> = dyn Fn() -> Vec<String> + 'a;
/// Starts the decorators that are due and reads every decorator's last record, by id.
type Tick<'a> = dyn FnMut(&[String], &[InputRow]) -> BTreeMap<String, DecorRecord> + 'a;
/// A read that gives a value, none, or why it failed.
type Reading<'a, T> = dyn FnMut() -> Result<Option<T>, HostError> + 'a;

/// What the extras read beyond the limits file.
pub struct Around<'a> {
    pub decorators: Box<Configured<'a>>,
    pub tick: Box<Tick<'a>>,
    /// The root config's working hours.
    pub working_hours: Box<Reading<'a, Value>>,
    /// The hint that new internal errors appeared.
    pub errors: Box<Reading<'a, String>>,
}

impl std::fmt::Debug for Around<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Around").finish_non_exhaustive()
    }
}

/// The poll's extras of one root.
#[derive(Debug)]
pub struct RootExtras<'a> {
    limits: PathBuf,
    around: Around<'a>,
}

impl<'a> RootExtras<'a> {
    /// Extras whose limits come from `limits` (`<meta>/limits.json`).
    #[must_use]
    pub const fn new(limits: PathBuf, around: Around<'a>) -> Self {
        Self { limits, around }
    }
}

/// Each workspace's claimed repos in the state, as a decorator is given them.
fn claims_of(state: &Value) -> BTreeMap<String, Vec<Claim>> {
    let Some(all) = state.get("workspaces").and_then(Value::as_object) else {
        return BTreeMap::new();
    };

    all.iter()
        .map(|(ws, record)| {
            let claims = record
                .get("repos")
                .and_then(Value::as_object)
                .map_or_default(|repos| {
                    repos
                        .iter()
                        .map(|(repo, claim)| Claim {
                            repo: repo.clone(),
                            branch: claim
                                .get("branch")
                                .and_then(Value::as_str)
                                .map(str::to_owned),
                            pr: claim.get("pr").and_then(Value::as_u64),
                        })
                        .collect()
                });

            (ws.clone(), claims)
        })
        .collect()
}

impl Extras<Value> for RootExtras<'_> {
    fn decorate(&mut self, list: &[Entry], state: &Value) -> Result<Option<Decorated>, HostError> {
        let ids = (self.around.decorators)();

        if ids.is_empty() {
            return Ok(None);
        }

        let records = (self.around.tick)(&ids, &decor_input(list, &claims_of(state)));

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
