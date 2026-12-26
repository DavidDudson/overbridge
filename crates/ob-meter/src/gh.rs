//! What a process spent of GitHub's budgets, by caller and resource, and the marker that tells other processes it met a
//! rate limit.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

/// The marker's file name in the meta folder.
pub const LIMIT_FILE: &str = "gh-limit";

/// How long a marker is worth reading, and so how long a wider limit is not narrowed.
pub const LIMIT_FRESH_MS: u64 = 5 * 60_000;

/// A GitHub budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Resource {
    GraphQl,
    Core,
    Search,
}

impl Resource {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::GraphQl => "graphql",
            Self::Core => "core",
            Self::Search => "search",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Spend {
    pub requests: u64,
    pub points: u64,
}

/// One caller's spend of one resource.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpendRow {
    pub caller: String,
    pub resource: Resource,
    pub spend: Spend,
}

/// Spend not yet written down.
#[derive(Debug, Default)]
pub struct Ledger(Mutex<BTreeMap<(String, Resource), Spend>>);

impl Ledger {
    #[must_use]
    pub const fn new() -> Self {
        Self(Mutex::new(BTreeMap::new()))
    }

    fn lock(&self) -> MutexGuard<'_, BTreeMap<(String, Resource), Spend>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn add(&self, caller: &str, resource: Resource, spent: Spend) {
        let mut all = self.lock();
        let held = all.entry((caller.to_owned(), resource)).or_default();

        held.requests = held.requests.saturating_add(spent.requests);
        held.points = held.points.saturating_add(spent.points);
        drop(all);
    }

    /// Takes every row.
    #[must_use]
    pub fn drain(&self) -> Vec<SpendRow> {
        std::mem::take(&mut *self.lock())
            .into_iter()
            .map(|((caller, resource), spend)| SpendRow {
                caller,
                resource,
                spend,
            })
            .collect()
    }
}

static LEDGER: Ledger = Ledger::new();
static CALLER: OnceLock<String> = OnceLock::new();
static MARKER: OnceLock<PathBuf> = OnceLock::new();

/// Name this process's spend and say where its marker goes; the first call wins.
pub fn init(caller: &str, meta: &Path) {
    CALLER.get_or_init(|| caller.to_owned());
    MARKER.get_or_init(|| meta.join(LIMIT_FILE));
}

/// The process's ledger.
#[must_use]
pub fn ledger() -> &'static Ledger {
    &LEDGER
}

/// Who this process's spend is charged to when the call names nobody.
#[must_use]
pub fn caller() -> &'static str {
    CALLER.get().map_or("other", String::as_str)
}

/// The budget `gh <args>` spends; `None` for one that asks GitHub nothing.
#[must_use]
pub fn resource_of<Word: AsRef<str>>(args: &[Word]) -> Option<Resource> {
    let mut words = args.iter().map(AsRef::as_ref);

    match words.next()? {
        "api" => {
            let path = words.find(|word| !word.starts_with('-'))?;
            let path = path.trim_start_matches('/');

            Some(match path {
                "graphql" => Resource::GraphQl,
                "rate_limit" => return None,
                _ if path.starts_with("search/") => Resource::Search,
                _ => Resource::Core,
            })
        }
        "search" => Some(Resource::Search),
        "run" | "workflow" | "cache" | "release" => Some(Resource::Core),
        "pr" | "issue" | "repo" | "label" | "project" => Some(Resource::GraphQl),
        _ => None,
    }
}

/// [`ran`] for a runner of any program: only `gh` counts.
pub fn spawned<Word: AsRef<str>>(program: &str, args: &[Word], ok: bool, stderr: &str) {
    if Path::new(program)
        .file_name()
        .is_some_and(|name| name == "gh")
    {
        ran(args, (!ok).then_some(stderr));
    }
}

/// What GitHub prints for a primary or secondary limit, and GraphQL's error type for one.
const LIMITED: [&str; 4] = [
    "api rate limit",
    "secondary rate limit",
    "rate limit exceeded",
    "abuse detection",
];

/// Whether a failure's text reads as a rate limit (case-insensitive, `RATE_LIMITED` as a whole word).
#[must_use]
pub fn is_rate_limited(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();

    if LIMITED.iter().any(|part| lower.contains(part)) {
        return true;
    }
    let bytes = lower.as_bytes();

    lower.match_indices("rate_limited").any(|(at, word)| {
        let before = at.checked_sub(1).and_then(|index| bytes.get(index));
        let after = bytes.get(at.saturating_add(word.len()));

        !before.copied().is_some_and(is_word) && !after.copied().is_some_and(is_word)
    })
}

const fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Secondary and abuse limits apply to every GitHub API, whichever budget the call spent.
#[must_use]
pub fn is_every_api(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();

    lower.contains("secondary rate limit") || lower.contains("abuse detection")
}

/// A rate limit some process met.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit {
    pub met_ms: u64,
    /// Only GraphQL's primary budget ran out, so REST may go on.
    pub graphql_only: bool,
}

/// The marker at `path`; `None` when there is none to read.
#[must_use]
pub fn read_limit(path: &Path) -> Option<Limit> {
    let text = std::fs::read_to_string(path).ok()?;
    let (met, scope) = text.trim().split_once(' ')?;

    Some(Limit {
        met_ms: met.parse().ok()?,
        graphql_only: scope == "graphql",
    })
}

/// Records `limit` at `path`. A fresh wider limit stays wider.
///
/// # Errors
/// The I/O error of the write.
pub fn write_limit(path: &Path, limit: Limit) -> std::io::Result<()> {
    let held_wider = read_limit(path).is_some_and(|held| {
        !held.graphql_only && limit.met_ms.saturating_sub(held.met_ms) < LIMIT_FRESH_MS
    });
    let scope = if limit.graphql_only && !held_wider {
        "graphql"
    } else {
        "all"
    };
    let temp = path.with_extension(std::process::id().to_string());

    std::fs::write(&temp, format!("{} {scope}\n", limit.met_ms))?;
    std::fs::rename(&temp, path)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| u64::try_from(since.as_millis()).ok())
        .unwrap_or_default()
}

/// Call once for each `gh` run that asks GitHub something.
///
/// `args` is without the program, `failure` the stderr of a run that failed. Charges one request (one point for GraphQL: the real cost is not in the output) and marks a
/// rate limit for the processes sharing the meta folder.
pub fn ran<Word: AsRef<str>>(args: &[Word], failure: Option<&str>) {
    let Some(resource) = resource_of(args) else {
        return;
    };
    LEDGER.add(
        caller(),
        resource,
        Spend {
            requests: 1,
            points: u64::from(resource == Resource::GraphQl),
        },
    );
    let Some(text) = failure.filter(|text| is_rate_limited(text)) else {
        return;
    };
    let limit = Limit {
        met_ms: now_ms(),
        graphql_only: resource == Resource::GraphQl && !is_every_api(text),
    };

    // a marker that cannot be written only costs the other processes their early pause
    if let Some(path) = MARKER.get() {
        write_limit(path, limit).unwrap_or_default();
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("api graphql -f query=x", Some(Resource::GraphQl))]
    #[case("api repos/o/r/pulls", Some(Resource::Core))]
    #[case("api --paginate search/issues?q=x", Some(Resource::Search))]
    #[case("search prs x", Some(Resource::Search))]
    #[case("pr view 3", Some(Resource::GraphQl))]
    #[case("run view 3", Some(Resource::Core))]
    #[case("api rate_limit", None)]
    #[case("auth token", None)]
    fn a_gh_call_spends_one_budget(#[case] line: &str, #[case] want: Option<Resource>) {
        let args: Vec<&str> = line.split(' ').collect();

        assert_eq!(resource_of(&args), want);
    }

    #[rstest]
    #[case("API rate limit exceeded for user ID 1", true)]
    #[case("You have exceeded a secondary rate limit", true)]
    #[case("{\"errors\":[{\"type\":\"RATE_LIMITED\"}]}", true)]
    #[case("abuse detection mechanism", true)]
    #[case("NOT_RATE_LIMITED_AT_ALL", false)]
    #[case("rate_limited_x", false)]
    #[case("Not Found", false)]
    fn reads_limits(#[case] text: &str, #[case] limited: bool) {
        assert_eq!(is_rate_limited(text), limited);
    }

    #[test]
    fn spend_adds_up_by_caller_and_resource_until_drained() {
        let ledger = Ledger::new();
        let one = Spend {
            requests: 1,
            points: 2,
        };
        ledger.add("sweep", Resource::Core, one);
        ledger.add("sweep", Resource::Core, one);
        let row = SpendRow {
            caller: "sweep".to_owned(),
            resource: Resource::Core,
            spend: Spend {
                requests: 2,
                points: 4,
            },
        };

        assert_eq!((ledger.drain(), ledger.drain()), (vec![row], vec![]));
    }

    #[test]
    fn a_fresh_wider_limit_is_not_narrowed() {
        let dir = std::env::temp_dir().join(format!("ob-meter-limit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(LIMIT_FILE);
        let limit = |met_ms, graphql_only| Limit {
            met_ms,
            graphql_only,
        };

        write_limit(&path, limit(1_000, false)).unwrap();
        write_limit(&path, limit(2_000, true)).unwrap();
        let fresh = read_limit(&path);
        write_limit(&path, limit(2_000 + LIMIT_FRESH_MS, true)).unwrap();
        let stale = read_limit(&path);
        std::fs::remove_dir_all(&dir).unwrap();

        assert_eq!(
            (fresh, stale),
            (
                Some(limit(2_000, false)),
                Some(limit(2_000 + LIMIT_FRESH_MS, true))
            )
        );
    }
}
