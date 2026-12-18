//! What the language-server nudges remember: when each rule last fired, which advice awaits its follow-up, and the event log
//! `overbridge history --by lsp` folds (`<meta>/lsp-rules/<ws>.jsonl`). The log holds a rule id, an event and a language, never
//! the command, the symbol or a path.
//!
//! Events per rule: `fire` (advice shown), `suppressed` (silenced by the window), `follow-up` (the next call used the `LSP` tool),
//! `repeat` (the next call was the same search or read) and `false-positive` (a repeated search whose output held files the
//! server does not index, so the advice was wrong to say a lookup answers it).

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use crate::history::append_trim;
use crate::util::private_dir;

pub(crate) const SYMBOL_GREP: &str = "symbol-grep";
pub(crate) const WHOLE_FILE_READ: &str = "whole-file-read";
pub(crate) const POST_EDIT_DIAGNOSTICS: &str = "post-edit-diagnostics";

/// Whether the workspace opted in to language servers: the marker `overbridge lsp enable` writes and obd keeps in step with the
/// state. Every LSP rule is silent without it, so no advice points at a tool that would refuse. A name that is not one plain
/// folder name never matches.
pub(crate) fn opted_in(meta: &Path, ws: &str) -> bool {
    !ws.is_empty()
        && !ws.starts_with('.')
        && !ws.contains(['/', '\\'])
        && meta.join("lsp-optin").join(ws).is_file()
}

/// The event log is cut to its newest half past this size.
const LOG_MAX_BYTES: u64 = 1024 * 1024;

/// The tunables, with the defaults the hook runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Tuning {
    /// One piece of advice silences the same advice for this long.
    pub window_ms: u64,
    /// A whole-file read shorter than this many lines is not worth an outline.
    pub whole_file_lines: u64,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            window_ms: 10 * 60_000,
            whole_file_lines: 300,
        }
    }
}

/// A call that matched a rule: the rule, what it was about (the symbol or the file; kept to compare the next call, never logged)
/// and the language it was in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Hit {
    pub rule: &'static str,
    pub key: String,
    pub lang: &'static str,
}

/// What one finished call was, as far as the rules care.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Seen {
    /// A call of the `LSP` tool or one of ours.
    Lsp,
    /// A call a rule matches; `stray` says its output named files a language server does not index.
    Hit {
        hit: Hit,
        stray: bool,
    },
    Other,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Pending {
    rule: String,
    key: String,
    lang: String,
    at: u64,
}

impl Pending {
    fn parse(item: &Value) -> Option<Self> {
        let text = |key: &str| item.get(key).and_then(Value::as_str).map(str::to_owned);

        Some(Self {
            rule: text("rule")?,
            key: text("key")?,
            lang: text("lang")?,
            at: item.get("at")?.as_u64()?,
        })
    }

    fn json(&self) -> Value {
        json!({"rule": self.rule, "key": self.key, "lang": self.lang, "at": self.at})
    }
}

#[derive(Debug, Default)]
struct Store {
    last: BTreeMap<String, u64>,
    pending: Option<Pending>,
    /// Files whose whole read was refused once, and when: the identical repeat passes.
    refused: BTreeMap<String, u64>,
    /// Diagnostics shown after an edit that no check has judged yet.
    shown: Option<Pending>,
}

impl Store {
    fn load(file: &Path) -> Option<Self> {
        let stored: Value = serde_json::from_str(&fs::read_to_string(file).ok()?).ok()?;
        let times = |key: &str| -> BTreeMap<String, u64> {
            stored
                .get(key)
                .and_then(Value::as_object)
                .map_or_default(|map| {
                    map.iter()
                        .filter_map(|(slot, at)| Some((slot.clone(), at.as_u64()?)))
                        .collect()
                })
        };
        let last = times("last");
        let refused = times("refused");
        let pending = stored.get("pending").and_then(Pending::parse);
        let shown = stored.get("shown").and_then(Pending::parse);

        Some(Self {
            last,
            pending,
            refused,
            shown,
        })
    }

    fn save(&self, file: &Path) {
        if let Some(parent) = file.parent() {
            drop(private_dir(parent));
        }
        drop(fs::write(
            file,
            json!({
                "last": self.last,
                "pending": self.pending.as_ref().map(Pending::json),
                "refused": self.refused,
                "shown": self.shown.as_ref().map(Pending::json),
            })
            .to_string(),
        ));
    }
}

fn silencing_slot(hit: &Hit) -> String {
    if hit.rule == WHOLE_FILE_READ {
        format!("{}:{}", hit.rule, hit.key)
    } else {
        hit.rule.to_owned()
    }
}

type Event = (String, &'static str, String);

/// What the call after a piece of advice says about it.
fn follow_up(pending: &Pending, seen: &Seen) -> Vec<Event> {
    let named = |event: &'static str| (pending.rule.clone(), event, pending.lang.clone());

    match seen {
        Seen::Lsp => vec![named("follow-up")],
        Seen::Hit { hit, stray } if hit.rule == pending.rule && hit.key == pending.key => {
            let mut found = vec![named("repeat")];
            if *stray {
                found.push(named("false-positive"));
            }
            found
        }
        Seen::Hit { .. } | Seen::Other => Vec::new(),
    }
}

/// Fires or silences `hit`, setting the pending follow-up when it fires.
fn advise(store: &mut Store, hit: &Hit, now: u64, tuning: Tuning) -> (Event, bool) {
    let slot = silencing_slot(hit);
    let silenced = store
        .last
        .get(&slot)
        .is_some_and(|last| now.saturating_sub(*last) < tuning.window_ms);

    if silenced {
        return (
            (hit.rule.to_owned(), "suppressed", hit.lang.to_owned()),
            false,
        );
    }

    store
        .last
        .retain(|_, at| now.saturating_sub(*at) < tuning.window_ms);
    store.last.insert(slot, now);
    store.pending = Some(Pending {
        rule: hit.rule.to_owned(),
        key: hit.key.clone(),
        lang: hit.lang.to_owned(),
        at: now,
    });

    ((hit.rule.to_owned(), "fire", hit.lang.to_owned()), true)
}

/// Folds one finished call into the store and the log; returns the hit to advise on, none when the window silenced it or no rule
/// matched. A call that matches nothing and finds no store leaves no file.
pub(crate) fn step(
    state_file: &Path,
    log_file: &Path,
    seen: &Seen,
    now: u64,
    tuning: Tuning,
) -> Option<Hit> {
    let stored = Store::load(state_file);
    let hit = match seen {
        Seen::Hit { hit, .. } => Some(hit),
        Seen::Lsp | Seen::Other => None,
    };

    if stored.is_none() && hit.is_none() {
        return None;
    }

    let mut store = stored.unwrap_or_default();
    let changed = hit.is_some() || store.pending.is_some();
    let mut events: Vec<Event> = store
        .pending
        .take()
        .filter(|pending| now.saturating_sub(pending.at) < tuning.window_ms)
        .map_or_default(|pending| follow_up(&pending, seen));
    let advised = hit.and_then(|item| {
        let (event, fired) = advise(&mut store, item, now, tuning);
        events.push(event);

        fired.then(|| item.clone())
    });

    if changed {
        store.save(state_file);
    }
    for event in &events {
        log_event(log_file, now, event);
    }

    advised
}

fn log_event(log_file: &Path, now: u64, event: &Event) {
    drop(append_trim(
        log_file,
        &json!({"kind": "lsp-rule", "at": now, "rule": event.0, "event": event.1, "lang": event.2}),
        LOG_MAX_BYTES,
    ));
}

/// Diagnostics were shown after an edit in `lang`: a fire, to be judged by the next check.
pub(crate) fn diagnostics_shown(state_file: &Path, log_file: &Path, lang: &str, now: u64) {
    let mut store = Store::load(state_file).unwrap_or_default();

    store.shown = Some(Pending {
        rule: POST_EDIT_DIAGNOSTICS.to_owned(),
        key: String::new(),
        lang: lang.to_owned(),
        at: now,
    });
    store.save(state_file);
    log_event(
        log_file,
        now,
        &(POST_EDIT_DIAGNOSTICS.to_owned(), "fire", lang.to_owned()),
    );
}

/// An `overbridge check` finished. When it passed after diagnostics were shown, the errors were false: a `false-positive`.
/// When it failed, they were `confirmed`. A check from long after the diagnostics says nothing about them.
pub(crate) fn check_finished(
    state_file: &Path,
    log_file: &Path,
    passed: bool,
    now: u64,
    tuning: Tuning,
) {
    let Some(mut store) = Store::load(state_file) else {
        return;
    };
    let Some(shown) = store.shown.take() else {
        return;
    };

    store.save(state_file);
    if now.saturating_sub(shown.at) < tuning.window_ms {
        let event = if passed {
            "false-positive"
        } else {
            "confirmed"
        };

        log_event(log_file, now, &(shown.rule, event, shown.lang));
    }
}

/// Whether the first whole read of a file is refused now. The identical repeat passes (and clears the refusal); a read the window
/// already silenced is not refused. A refusal is a fire: it counts, and the next call is judged as a follow-up or a repeat.
pub(crate) fn refuse_once(
    state_file: &Path,
    log_file: &Path,
    hit: &Hit,
    now: u64,
    tuning: Tuning,
) -> bool {
    let mut store = Store::load(state_file).unwrap_or_default();
    let repeated = store
        .refused
        .remove(&hit.key)
        .is_some_and(|at| now.saturating_sub(at) < tuning.window_ms);

    if repeated {
        store.save(state_file);

        return false;
    }

    store
        .refused
        .retain(|_, at| now.saturating_sub(*at) < tuning.window_ms);

    let (event, fired) = advise(&mut store, hit, now, tuning);

    if fired {
        store.refused.insert(hit.key.clone(), now);
        store.save(state_file);
        log_event(log_file, now, &event);
    }

    fired
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn only_a_workspace_with_its_marker_is_opted_in() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("lsp-optin")).unwrap();
        fs::write(dir.path().join("lsp-optin/yes"), "").unwrap();

        for (ws, want) in [
            ("yes", true),
            ("no", false),
            ("", false),
            (".", false),
            ("../yes", false),
            ("a/../yes", false),
        ] {
            assert_eq!(opted_in(dir.path(), ws), want, "{ws:?}");
        }
    }

    fn hit(rule: &'static str, key: &str) -> Seen {
        Seen::Hit {
            hit: Hit {
                rule,
                key: key.to_owned(),
                lang: "rust",
            },
            stray: false,
        }
    }

    fn events(log: &Path) -> Vec<String> {
        fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .map(|line| {
                let record: Value = serde_json::from_str(line).unwrap();
                format!(
                    "{} {}",
                    record["rule"].as_str().unwrap(),
                    record["event"].as_str().unwrap()
                )
            })
            .collect()
    }

    #[test]
    fn counts_fires_and_what_the_window_silenced() {
        let dir = tempfile::tempdir().unwrap();
        let (state, log) = (dir.path().join("ws.json"), dir.path().join("ws.jsonl"));
        let tuning = Tuning::default();
        let call = hit(SYMBOL_GREP, "frame_len");

        assert!(step(&state, &log, &call, 1_000, tuning).is_some());
        assert!(step(&state, &log, &hit(SYMBOL_GREP, "other_name"), 2_000, tuning).is_none());
        assert!(step(&state, &log, &call, 1_000 + tuning.window_ms, tuning).is_some());

        assert_eq!(
            events(&log),
            vec![
                "symbol-grep fire",
                "symbol-grep suppressed",
                "symbol-grep fire",
            ]
        );
    }

    #[test]
    fn a_whole_file_read_is_silenced_per_file() {
        let dir = tempfile::tempdir().unwrap();
        let (state, log) = (dir.path().join("ws.json"), dir.path().join("ws.jsonl"));
        let tuning = Tuning::default();

        assert!(step(&state, &log, &hit(WHOLE_FILE_READ, "a.rs"), 1, tuning).is_some());
        assert!(step(&state, &log, &hit(WHOLE_FILE_READ, "b.rs"), 2, tuning).is_some());
        assert!(step(&state, &log, &hit(WHOLE_FILE_READ, "a.rs"), 3, tuning).is_none());
    }

    #[test]
    fn the_next_call_decides_follow_up_or_repeat() {
        let dir = tempfile::tempdir().unwrap();
        let (state, log) = (dir.path().join("ws.json"), dir.path().join("ws.jsonl"));
        let tuning = Tuning::default();
        let stray = Seen::Hit {
            hit: Hit {
                rule: SYMBOL_GREP,
                key: "frame_len".to_owned(),
                lang: "rust",
            },
            stray: true,
        };

        step(&state, &log, &hit(SYMBOL_GREP, "frame_len"), 1, tuning);
        step(&state, &log, &Seen::Lsp, 2, tuning);
        step(
            &state,
            &log,
            &hit(SYMBOL_GREP, "frame_len"),
            3 + tuning.window_ms,
            tuning,
        );
        step(&state, &log, &stray, 4 + tuning.window_ms, tuning);
        step(&state, &log, &Seen::Other, 5 + tuning.window_ms, tuning);
        step(&state, &log, &Seen::Lsp, 6 + tuning.window_ms, tuning);

        assert_eq!(
            events(&log),
            vec![
                "symbol-grep fire",
                "symbol-grep follow-up",
                "symbol-grep fire",
                "symbol-grep repeat",
                "symbol-grep false-positive",
                "symbol-grep suppressed",
            ]
        );
    }

    #[test]
    fn a_whole_read_is_refused_once_and_the_identical_repeat_passes() {
        let dir = tempfile::tempdir().unwrap();
        let (state, log) = (dir.path().join("ws.json"), dir.path().join("ws.jsonl"));
        let tuning = Tuning::default();
        let found = Hit {
            rule: WHOLE_FILE_READ,
            key: "a.rs".to_owned(),
            lang: "rust",
        };

        assert!(refuse_once(&state, &log, &found, 1, tuning));
        assert!(!refuse_once(&state, &log, &found, 2, tuning));
        // the passed read finishes and is seen as a repeat, not advised again
        assert!(step(&state, &log, &hit(WHOLE_FILE_READ, "a.rs"), 3, tuning).is_none());
        // a refusal older than the window no longer counts as the first
        assert!(refuse_once(
            &state,
            &log,
            &found,
            4 + tuning.window_ms,
            tuning
        ));
        assert_eq!(
            events(&log),
            vec![
                "whole-file-read fire",
                "whole-file-read repeat",
                "whole-file-read suppressed",
                "whole-file-read fire",
            ]
        );
    }

    #[test]
    fn a_check_judges_the_diagnostics_shown_before_it() {
        let dir = tempfile::tempdir().unwrap();
        let (state, log) = (dir.path().join("ws.json"), dir.path().join("ws.jsonl"));
        let tuning = Tuning::default();

        check_finished(&state, &log, true, 1, tuning);
        diagnostics_shown(&state, &log, "rust", 10);
        check_finished(&state, &log, true, 20, tuning);
        check_finished(&state, &log, true, 30, tuning);
        diagnostics_shown(&state, &log, "rust", 40);
        check_finished(&state, &log, false, 50, tuning);
        diagnostics_shown(&state, &log, "rust", 60);
        check_finished(&state, &log, true, 61 + tuning.window_ms, tuning);

        assert_eq!(
            events(&log),
            vec![
                "post-edit-diagnostics fire",
                "post-edit-diagnostics false-positive",
                "post-edit-diagnostics fire",
                "post-edit-diagnostics confirmed",
                "post-edit-diagnostics fire",
            ]
        );
    }

    #[test]
    fn a_call_no_rule_matches_leaves_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let (state, log) = (dir.path().join("ws.json"), dir.path().join("ws.jsonl"));

        assert!(step(&state, &log, &Seen::Other, 1, Tuning::default()).is_none());
        assert!(!state.exists() && !log.exists());
    }
}
