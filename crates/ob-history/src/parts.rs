//! What each source of the perf views keeps between rebuilds, so an unchanged one is not parsed again.

use std::collections::BTreeMap;
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::error::HistoryError;
use crate::lean::{Interner, Lean};
use crate::prices::Prices;
use crate::record::Record;
use crate::series::{self, Series};
use crate::store::{self, Logs, Stamp};
use crate::{calls, prs, reach, reviews, stages, summary};

/// Workspaces parsed at once, so the peak is this many of the largest.
const WIDTH: usize = 4;

/// The longest window that has a start.
const RECENT_MS: f64 = 604_800_000.0;

/// The engine errors' key in `<meta>/engine-errors`.
const ENGINE_KEY: &str = "@engine";

/// One workspace as the views need it.
#[derive(Debug)]
pub(crate) struct WsPart {
    /// The records a window with a start can hold, in file order.
    pub(crate) recent: Vec<Record>,
    /// Every check, denial and reclaim, for the all-time views.
    pub(crate) lean: Lean,
    pub(crate) summary: summary::Summary,
    pub(crate) timeline: stages::Timeline,
    pub(crate) lives: Vec<reach::Life>,
    pub(crate) calls: calls::Held,
    pub(crate) prs: prs::Facts,
    pub(crate) panels: Vec<reviews::Panel>,
    pub(crate) last_turn: Option<f64>,
    /// The times of the oldest and newest record.
    pub(crate) first_at: Option<f64>,
    pub(crate) last_at: Option<f64>,
}

/// The time of the newest prompt or stop in `records`.
fn last_turn_at(records: &[Record]) -> Option<f64> {
    records
        .iter()
        .filter_map(|rec| {
            if let Record::Claude(ch) = rec
                && (ch.event == "Stop" || ch.event == "UserPromptSubmit")
            {
                Some(ch.at)
            } else {
                None
            }
        })
        .reduce(f64::max)
}

/// `rec` as far as a window reads it, none for a kind no window folds from the records.
fn windowed(mut rec: Record) -> Option<Record> {
    if let Record::Context(context) = &mut rec {
        context.loads = Vec::new();
        return Some(rec);
    }
    matches!(
        rec,
        Record::Claude(_)
            | Record::Usage(_)
            | Record::Subagent(_)
            | Record::Check(_)
            | Record::Turn(_)
            | Record::Denial(_)
            | Record::Reclaim(_)
    )
    .then_some(rec)
}

impl WsPart {
    fn new(ws: &str, records: Vec<Record>, prices: Option<&Prices>, now: f64) -> Self {
        let dated: Vec<&Record> = records.iter().filter(|rec| rec.at() >= 0.0).collect();
        let summary = summary::fold(&dated, prices);
        let first_at = dated.iter().map(|rec| rec.at()).reduce(f64::min);
        let last_at = dated.iter().map(|rec| rec.at()).reduce(f64::max);
        let mut strings = Interner::default();
        let calls = calls::Held::new(ws, &dated, now, &mut strings);
        let prs = prs::facts(&dated, prices);
        let lean = Lean::new(&dated, &mut strings);
        let timeline = stages::Timeline::new(&records, prices);
        let panels = reviews::panels(&records, prices);
        let lives = reach::lives(&dated);
        let last_turn = last_turn_at(&records);
        let floor = now - RECENT_MS;
        let mut recent: Vec<Record> = records
            .into_iter()
            .filter(|rec| rec.at() >= floor)
            .filter_map(windowed)
            .map(|rec| {
                if let Record::Claude(event) = rec {
                    Record::Claude(event.shared(&mut strings))
                } else {
                    rec
                }
            })
            .collect();
        recent.shrink_to_fit();
        Self {
            recent,
            lean,
            summary,
            timeline,
            lives,
            calls,
            prs,
            panels,
            last_turn,
            first_at,
            last_at,
        }
    }
}

#[derive(Debug)]
struct Entry<Part> {
    stamp: Stamp,
    /// The `now` the part was built at; it holds for that time and later ones.
    built: f64,
    part: Arc<Part>,
}

type Shelf<Part> = BTreeMap<String, Entry<Part>>;

#[derive(Debug, Default)]
struct Shelves {
    /// The prices the history parts were costed at.
    prices: Option<Prices>,
    history: Shelf<WsPart>,
    usage: Shelf<series::Part>,
    errors: Shelf<Errors>,
}

/// The parts of the last rebuild, kept for the next one.
#[derive(Default)]
pub struct Parts(Mutex<Shelves>);

impl std::fmt::Debug for Parts {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Parts").finish_non_exhaustive()
    }
}

/// The engine error records.
#[derive(Debug, Default)]
pub(crate) struct Errors(pub(crate) Vec<Record>);

/// Every source as of one rebuild.
pub(crate) struct Loaded {
    /// By workspace, in name order.
    pub(crate) history: Vec<(String, Arc<WsPart>)>,
    pub(crate) series: Series,
    pub(crate) errors: Arc<Errors>,
}

impl Parts {
    /// Reads every source that changed since the last load and takes the rest as held.
    ///
    /// # Errors
    /// A reader thread panicked.
    pub(crate) fn load(
        &self,
        logs: &dyn Logs,
        prices: Option<&Prices>,
        now: f64,
    ) -> Result<Loaded, HistoryError> {
        let mut shelves = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if shelves.prices.as_ref() != prices {
            shelves.history.clear();
            shelves.prices = prices.cloned();
        }
        let source = Source { logs, now };
        let history = source.refresh(
            &mut shelves.history,
            "history",
            logs.workspaces("history"),
            |ws, bytes| WsPart::new(ws, store::parse(bytes), prices, now),
        )?;
        let usage = source.refresh(
            &mut shelves.usage,
            "usage-history",
            logs.workspaces("usage-history"),
            |key, bytes| series::Part::new(key, bytes, now),
        )?;
        let errors = source.refresh(
            &mut shelves.errors,
            "engine-errors",
            vec![ENGINE_KEY.to_owned()],
            |_, bytes| {
                let mut errors = store::parse(bytes);
                errors.retain(|rec| matches!(rec, Record::EngineError(_)));
                errors.shrink_to_fit();
                Errors(errors)
            },
        )?;
        drop(shelves);
        Ok(Loaded {
            history,
            series: series::assemble(
                usage
                    .iter()
                    .map(|(key, part)| (key.as_str(), part.as_ref())),
            ),
            errors: errors.into_iter().next().map_or_default(|(_, part)| part),
        })
    }
}

#[derive(Clone, Copy)]
struct Source<'a> {
    logs: &'a dyn Logs,
    now: f64,
}

impl Source<'_> {
    /// The part of each of `names`, built from its lines unless `cache` holds it at the source's stamp; `cache` is left with
    /// these names only.
    fn refresh<Part: Send + Sync>(
        self,
        cache: &mut Shelf<Part>,
        dir: &str,
        names: Vec<String>,
        build: impl Fn(&str, &[u8]) -> Part + Sync,
    ) -> Result<Vec<(String, Arc<Part>)>, HistoryError> {
        let held: &Shelf<Part> = cache;
        let one = |ws: &str| {
            let stamp = self.logs.stamp(dir, ws);
            let kept = held
                .get(ws)
                .filter(|entry| stamp == Some(entry.stamp) && self.now >= entry.built);
            if let Some(entry) = kept {
                let part = Arc::clone(&entry.part);
                return (Arc::clone(&part), Some(Entry { part, ..*entry }));
            }
            // the stamp is read first: rows added while reading leave it behind, so the next load reads again
            let bytes = self.logs.lines(dir, ws);
            let part = Arc::new(build(ws, &bytes));
            // no lines where the stamp counts rows is a failed read, never held
            let entry = stamp
                .filter(|stamp| stamp.rows == 0 || !bytes.is_empty())
                .map(|stamp| Entry {
                    stamp,
                    built: self.now,
                    part: Arc::clone(&part),
                });
            (part, entry)
        };
        let folded = fan_out(names.len(), |idx| names.get(idx).map(|ws| one(ws)))?;
        let mut kept = Shelf::new();
        let mut out = Vec::with_capacity(names.len());
        for (ws, (part, entry)) in names.into_iter().zip(folded.into_iter().flatten()) {
            if let Some(entry) = entry {
                kept.insert(ws.clone(), entry);
            }
            out.push((ws, part));
        }
        *cache = kept;
        Ok(out)
    }
}

/// `work` of each index below `count`, in index order, on at most `WIDTH` threads.
#[expect(
    clippy::needless_collect,
    reason = "every thread starts before the first join"
)]
fn fan_out<Out: Send>(
    count: usize,
    work: impl Fn(usize) -> Out + Sync,
) -> Result<Vec<Out>, HistoryError> {
    let width = std::thread::available_parallelism()
        .map_or(1, NonZeroUsize::get)
        .min(WIDTH)
        .min(count);
    let next = AtomicUsize::new(0);
    let run = || {
        std::iter::from_fn(|| {
            let idx = next.fetch_add(1, Ordering::Relaxed);
            (idx < count).then(|| (idx, work(idx)))
        })
        .collect::<Vec<_>>()
    };
    let mut done: Vec<(usize, Out)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..width).map(|_| scope.spawn(run)).collect();
        handles
            .into_iter()
            .map(|handle| handle.join().map_err(|_panic| HistoryError::ReaderPanicked))
            .collect::<Result<Vec<_>, _>>()
    })?
    .into_iter()
    .flatten()
    .collect();
    done.sort_by_key(|(idx, _)| *idx);
    Ok(done.into_iter().map(|(_, out)| out).collect())
}
