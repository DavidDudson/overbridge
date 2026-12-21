//! The root config the pane reads, kept until its file changes, and the time limits it sets for the pane's children and git reads.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_config::{RootLayers, load_root_layers};
use ob_top_cmd::Failure;

/// The config is read again when it is older than this, in ms, though its file looks unchanged.
const RELOAD_MS: u64 = 30_000;

/// `timeouts.refresh-seconds` unless the root config sets it.
const CHILD_SECONDS: u64 = 180;

/// `timeouts.git-seconds` unless the root config sets it.
const GIT_SECONDS: u64 = 30;

/// The clock of a cache, in ms.
type Clock<'a> = Box<dyn Fn() -> u64 + 'a>;

/// A file's modification time, none when it cannot be read.
type Stat<'a> = Box<dyn Fn(&Path) -> Option<SystemTime> + 'a>;

/// What the root config reads as.
pub(crate) type Layers = Result<RootLayers, Failure>;

/// How long the pane lets its children and git reads run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    /// A press or refresh child.
    pub child: Duration,
    /// A git read.
    pub git: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            child: Duration::from_secs(CHILD_SECONDS),
            git: Duration::from_secs(GIT_SECONDS),
        }
    }
}

impl Limits {
    /// The limits `layers` set; the defaults when the config is broken or leaves one out.
    pub(crate) fn of(layers: &Layers) -> Self {
        let seconds = |kind: &str, default: Duration| {
            layers
                .as_ref()
                .ok()
                .and_then(|root| root.to_json().get("timeouts")?.get(kind)?.as_u64())
                .filter(|secs| *secs > 0)
                .map_or(default, Duration::from_secs)
        };
        let defaults = Self::default();

        Self {
            child: seconds("refresh", defaults.child),
            git: seconds("git", defaults.git),
        }
    }

    /// The limits of the root config at `file`.
    pub(crate) fn load(file: &Path) -> Self {
        Self::of(&load(file))
    }
}

fn load(file: &Path) -> Layers {
    load_root_layers(file).map_err(|fault| Failure(fault.to_string()))
}

struct Kept {
    at: u64,
    stamp: Option<SystemTime>,
    layers: Rc<Layers>,
}

/// The root config of one file: read again when the file's modification time moves or the read is 30 s old.
pub(crate) struct RootCache<'a> {
    file: PathBuf,
    now_ms: Clock<'a>,
    stat: Stat<'a>,
    read: Box<dyn Fn(&Path) -> Layers + 'a>,
    kept: Option<Kept>,
}

impl std::fmt::Debug for RootCache<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("RootCache")
            .field("file", &self.file)
            .finish_non_exhaustive()
    }
}

impl<'a> RootCache<'a> {
    /// The cache of the config at `file`, from this machine's clock and files.
    pub(crate) fn new(file: PathBuf) -> Self {
        Self::with(
            file,
            Box::new(|| {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .ok()
                    .and_then(|since| u64::try_from(since.as_millis()).ok())
                    .unwrap_or_default()
            }),
            Box::new(|path| {
                std::fs::metadata(path)
                    .and_then(|meta| meta.modified())
                    .ok()
            }),
            Box::new(load),
        )
    }

    /// The cache with its clock, `stat` and reader given.
    pub(crate) fn with(
        file: PathBuf,
        now_ms: Clock<'a>,
        stat: Stat<'a>,
        read: Box<dyn Fn(&Path) -> Layers + 'a>,
    ) -> Self {
        Self {
            file,
            now_ms,
            stat,
            read,
            kept: None,
        }
    }

    /// The config as of now.
    pub(crate) fn layers(&mut self) -> Rc<Layers> {
        let now = (self.now_ms)();
        let stamp = (self.stat)(&self.file);

        if let Some(kept) = &self.kept
            && kept.stamp == stamp
            && now.saturating_sub(kept.at) < RELOAD_MS
        {
            return Rc::clone(&kept.layers);
        }
        let layers = Rc::new((self.read)(&self.file));

        self.kept = Some(Kept {
            at: now,
            stamp,
            layers: Rc::clone(&layers),
        });

        layers
    }

    /// The limits of the config as of now.
    pub(crate) fn limits(&mut self) -> Limits {
        Limits::of(&self.layers())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use ob_config::root_layers_from;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn layers(raw: &serde_json::Value) -> Layers {
        root_layers_from(Some(raw), "config.yml").map_err(|fault| Failure(fault.to_string()))
    }

    #[test]
    fn the_limits_come_from_the_timeouts_block() {
        let secs = Duration::from_secs;
        let cases = [
            (layers(&json!({})), Limits::default()),
            (
                layers(&json!({ "timeouts": { "refresh-seconds": 300, "git-seconds": 7 } })),
                Limits {
                    child: secs(300),
                    git: secs(7),
                },
            ),
            (
                layers(&json!({ "timeouts": { "git-seconds": 9 } })),
                Limits {
                    child: secs(180),
                    git: secs(9),
                },
            ),
            (Err(Failure("broken".to_owned())), Limits::default()),
        ];

        for (found, want) in cases {
            assert_eq!(Limits::of(&found), want);
        }
        assert_eq!(Limits::default().child, secs(180));
        assert_eq!(Limits::default().git, secs(30));
    }

    #[test]
    fn the_config_is_read_again_when_its_file_moves_or_it_is_30s_old() {
        let clock = Cell::new(1_000_u64);
        let mtime = Cell::new(1_u64);
        let reads = Cell::new(0_u32);
        let mut cache = RootCache::with(
            PathBuf::from("config.yml"),
            Box::new(|| clock.get()),
            Box::new(|_| Some(UNIX_EPOCH + Duration::from_secs(mtime.get()))),
            Box::new(|_| {
                reads.set(reads.get() + 1);

                layers(&json!({ "timeouts": { "refresh-seconds": 100 + reads.get() } }))
            }),
        );
        // (clock ms, file mtime s, reads after the call, refresh limit after the call)
        let steps = [
            (1_000, 1, 1, 101),
            (30_999, 1, 1, 101),
            (31_000, 1, 2, 102),
            (31_001, 2, 3, 103),
            (31_002, 2, 3, 103),
        ];

        for (now, at, count, want) in steps {
            clock.set(now);
            mtime.set(at);

            assert_eq!(cache.limits().child, Duration::from_secs(want), "{now}");
            assert_eq!(reads.get(), count, "{now}");
        }
    }
}
