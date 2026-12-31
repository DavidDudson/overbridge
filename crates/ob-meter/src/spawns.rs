//! Process spawns by program, subcommand word, caller and bucket.
//!
//! Pure: the daemon feeds [`Tracker`] from the kernel's process events, and where the kernel refuses them each
//! overbridge process counts its own spawn sites.
//!
//! Nothing here keeps an argument: a word is stored only when it is in `WORDS`.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsStr;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

/// Programs with a recorded subcommand: the flags that take a value before it, and the words worth keeping.
struct Words {
    program: &'static str,
    valued: &'static [&'static str],
    kept: &'static [&'static str],
}

const OB_WORDS: &[&str] = &[
    "add",
    "admin",
    "agent-exec",
    "ahead",
    "app",
    "armada",
    "artifacts",
    "automation",
    "block",
    "branches",
    "browser",
    "check",
    "checkout",
    "ci",
    "cleanup",
    "comment-recommend",
    "config",
    "decorators",
    "diff",
    "explore",
    "ext",
    "find",
    "findings",
    "fmt",
    "frames",
    "gh",
    "go",
    "guard",
    "gui",
    "handoff",
    "help",
    "history",
    "hook",
    "icebox",
    "inbox",
    "init",
    "item",
    "keep",
    "layout",
    "local-review",
    "logs",
    "lsp",
    "mcp",
    "migrate",
    "model",
    "mods",
    "native-tools",
    "new",
    "next",
    "pause",
    "phase",
    "plan",
    "pr",
    "prereqs",
    "priority",
    "propose",
    "providers",
    "prs",
    "reclaim",
    "relaunch",
    "release",
    "render",
    "repo",
    "request",
    "review",
    "rm",
    "sandbox",
    "scratch-tree",
    "send",
    "serve",
    "shell",
    "ship",
    "shot",
    "sidebar",
    "silence",
    "skill",
    "stack",
    "start",
    "stats",
    "status",
    "sync-main",
    "tab",
    "task",
    "thaw",
    "top",
    "up",
    "upgrade",
    "usage",
    "wait",
    "watch",
    "whip",
    "whoami",
    "worklist",
];

const WORDS: &[Words] = &[
    Words {
        program: "git",
        valued: &[
            "-C",
            "-c",
            "--git-dir",
            "--work-tree",
            "--namespace",
            "--exec-path",
        ],
        kept: &[
            "add",
            "apply",
            "branch",
            "cat-file",
            "check-ignore",
            "checkout",
            "cherry-pick",
            "clone",
            "commit",
            "config",
            "describe",
            "diff",
            "diff-index",
            "diff-tree",
            "fetch",
            "for-each-ref",
            "hash-object",
            "init",
            "log",
            "ls-files",
            "ls-remote",
            "ls-tree",
            "merge",
            "merge-base",
            "merge-tree",
            "mv",
            "pull",
            "push",
            "rebase",
            "reflog",
            "remote",
            "reset",
            "restore",
            "rev-list",
            "rev-parse",
            "rm",
            "show",
            "show-ref",
            "stash",
            "status",
            "switch",
            "symbolic-ref",
            "tag",
            "update-index",
            "update-ref",
            "worktree",
            "write-tree",
        ],
    },
    Words {
        program: "gh",
        valued: &["-R", "--repo", "--hostname"],
        kept: &[
            "api", "auth", "issue", "label", "pr", "release", "repo", "run", "search", "stack",
            "workflow",
        ],
    },
    Words {
        program: "ob",
        valued: &[],
        kept: OB_WORDS,
    },
];

/// Rows one drain keeps; the rest fold into one row per bucket.
const MAX_ROWS: usize = 40;
/// How far up a process's ancestors an actor is looked for.
const MAX_DEPTH: u8 = 32;
pub const FOLDED: &str = "(other programs)";
pub const GONE: &str = "(exited)";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Bucket {
    Overbridge,
    Check,
    Agent,
    Other,
}

impl Bucket {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Overbridge => "overbridge",
            Self::Check => "check",
            Self::Agent => "agent",
            Self::Other => "other",
        }
    }
}

/// A program's name without the path or the Nix wrapper dressing, which the kernel cuts to 15 bytes.
#[must_use]
pub fn program_name(program: &OsStr) -> String {
    let name = Path::new(program)
        .file_name()
        .unwrap_or(program)
        .to_string_lossy();
    let Some(wrapped) = name.strip_prefix('.') else {
        return name.into_owned();
    };

    wrapped
        .rsplit_once("-wr")
        .map_or(wrapped, |(base, _cut)| base)
        .to_owned()
}

/// The subcommand of `program` in `args` (the words after its name), when it is one we keep.
#[must_use]
pub fn word<Arg: AsRef<OsStr>>(
    program: &str,
    args: impl IntoIterator<Item = Arg>,
) -> Option<&'static str> {
    let program = if program == "overbridge" {
        "ob"
    } else {
        program
    };
    let table = WORDS.iter().find(|entry| entry.program == program)?;
    let mut args = args.into_iter();

    while let Some(arg) = args.next() {
        let arg = arg.as_ref().to_str()?;
        if table.valued.contains(&arg) {
            args.next();
        } else if !arg.starts_with('-') {
            return table.kept.iter().copied().find(|known| *known == arg);
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key {
    pub program: String,
    pub word: &'static str,
    pub caller: String,
    pub bucket: Bucket,
}

#[derive(Debug, Default)]
pub struct Tally(BTreeMap<Key, u64>);

impl Tally {
    pub fn add(&mut self, key: Key) {
        let count = self.0.entry(key).or_default();
        *count = count.saturating_add(1);
    }

    /// The counts since the last drain, largest first, at most `MAX_ROWS` plus one folded row per bucket.
    pub fn drain(&mut self) -> Vec<(Key, u64)> {
        let mut rows: Vec<(Key, u64)> = std::mem::take(&mut self.0).into_iter().collect();
        rows.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));

        let mut folded = BTreeMap::<Bucket, u64>::new();
        for (key, count) in rows.split_off(rows.len().min(MAX_ROWS)) {
            let total = folded.entry(key.bucket).or_default();
            *total = total.saturating_add(count);
        }
        rows.extend(folded.into_iter().map(|(bucket, count)| {
            let key = Key {
                program: FOLDED.to_owned(),
                word: "",
                caller: String::new(),
                bucket,
            };
            (key, count)
        }));
        rows
    }
}

/// What the I/O layer could read of a live process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub parent: u32,
    pub program: String,
    pub args: Vec<String>,
}

/// Who a process's spawns are attributed to: its nearest overbridge or agent ancestor, itself included.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Actor {
    caller: String,
    bucket: Bucket,
}

impl Actor {
    fn outside() -> Self {
        Self {
            caller: "other".to_owned(),
            bucket: Bucket::Other,
        }
    }

    /// The actor of a process that runs `program` under `self`. Everything under a check stays a check's.
    fn running(self, program: &str, args: &[String]) -> Self {
        let in_check = self.bucket == Bucket::Check;
        match program {
            "claude" | "agy" => Self {
                caller: program.to_owned(),
                bucket: if in_check {
                    Bucket::Check
                } else {
                    Bucket::Agent
                },
            },
            "ob" | "obd" | "ob-hook" | "overbridge" => {
                let word = word(program, args);
                Self {
                    caller: word.map_or_else(|| program.to_owned(), |word| format!("ob {word}")),
                    bucket: if in_check || word == Some("check") {
                        Bucket::Check
                    } else {
                        Bucket::Overbridge
                    },
                }
            }
            _ => self,
        }
    }
}

/// Follows the process tree from fork, exec and exit events. `resolve` reads a process the events did not show.
#[derive(Debug, Default)]
pub struct Tracker {
    actors: HashMap<u32, Actor>,
    tally: Tally,
}

impl Tracker {
    fn actor(&mut self, pid: u32, depth: u8, resolve: &dyn Fn(u32) -> Option<Seen>) -> Actor {
        if let Some(actor) = self.actors.get(&pid) {
            return actor.clone();
        }
        let Some(seen) = (depth < MAX_DEPTH && pid > 1)
            .then(|| resolve(pid))
            .flatten()
        else {
            return Actor::outside();
        };
        let actor = self
            .actor(seen.parent, depth.saturating_add(1), resolve)
            .running(&seen.program, &seen.args);
        self.actors.insert(pid, actor.clone());
        actor
    }

    pub fn fork(&mut self, parent: u32, child: u32, resolve: &dyn Fn(u32) -> Option<Seen>) {
        let actor = self.actor(parent, 0, resolve);
        self.actors.insert(child, actor);
    }

    pub fn exec(&mut self, pid: u32, resolve: &dyn Fn(u32) -> Option<Seen>) {
        let seen = resolve(pid);
        // the actor before this exec: inherited at fork, else the parent's
        let actor = match (self.actors.get(&pid), &seen) {
            (Some(actor), _) => actor.clone(),
            (None, Some(seen)) => self.actor(seen.parent, 0, resolve),
            (None, None) => Actor::outside(),
        };
        let (program, args) = seen.map_or_else(
            || (GONE.to_owned(), Vec::new()),
            |seen| (seen.program, seen.args),
        );
        self.tally.add(Key {
            word: word(&program, &args).unwrap_or(""),
            program: program.clone(),
            caller: actor.caller.clone(),
            bucket: actor.bucket,
        });
        self.actors.insert(pid, actor.running(&program, &args));
    }

    pub fn exit(&mut self, pid: u32) {
        self.actors.remove(&pid);
    }

    /// After lost events the map may name dead or reused pids.
    pub fn forget(&mut self) {
        self.actors.clear();
    }

    pub fn drain(&mut self) -> Vec<(Key, u64)> {
        self.tally.drain()
    }
}

/// This process's own spawn sites, for where the kernel's events are not to be had.
static SITES: Mutex<Tally> = Mutex::new(Tally(BTreeMap::new()));

/// One spawn of this process, for the callers that keep their own child count.
pub fn site<Arg: AsRef<OsStr>>(program: &OsStr, args: impl IntoIterator<Item = Arg>) {
    let program = program_name(program);
    let caller = crate::gh::caller();
    let key = Key {
        word: word(&program, args).unwrap_or(""),
        program,
        caller: if caller == "obd" {
            caller.to_owned()
        } else {
            format!("ob {caller}")
        },
        bucket: if caller.starts_with("check") {
            Bucket::Check
        } else {
            Bucket::Overbridge
        },
    };
    SITES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .add(key);
}

pub fn drain_sites() -> Vec<(Key, u64)> {
    SITES.lock().unwrap_or_else(PoisonError::into_inner).drain()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case("git", &["-C", "/secret/dir", "rev-parse", "HEAD"], Some("rev-parse"))]
    #[case("git", &["--no-pager", "my-alias"], None)]
    #[case("gh", &["-R", "o/r", "pr", "view"], Some("pr"))]
    #[case("overbridge", &["check", "repo"], Some("check"))]
    #[case("rg", &["status"], None)]
    fn only_known_words_are_kept(
        #[case] program: &str,
        #[case] args: &[&str],
        #[case] expected: Option<&str>,
    ) {
        assert_eq!(word(program, args), expected);
    }

    #[rstest]
    #[case("/usr/bin/git", "git")]
    #[case(".claude-wrapped", "claude")]
    #[case(".ob-gui-wrappe", "ob-gui")]
    fn names_lose_paths_and_wrappers(#[case] raw: &str, #[case] expected: &str) {
        assert_eq!(program_name(OsStr::new(raw)), expected);
    }

    fn tree(pid: u32) -> Option<Seen> {
        let (parent, program, args): (u32, &str, &[&str]) = match pid {
            10 => (1, "claude", &[]),
            20 => (10, "ob", &["check", "repo"]),
            21 => (20, "cargo", &["test"]),
            30 => (1, "tmux", &[]),
            40 => (10, "git", &["status"]),
            _ => return None,
        };
        Some(Seen {
            parent,
            program: program.to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        })
    }

    #[test]
    fn an_exec_counts_for_its_nearest_ancestor() {
        let mut tracker = Tracker::default();
        for pid in [20, 21, 30, 40, 99] {
            tracker.exec(pid, &tree);
        }
        let rows: Vec<(String, String, &str)> = tracker
            .drain()
            .into_iter()
            .map(|(key, _)| (key.program, key.caller, key.bucket.name()))
            .collect();

        let row =
            |program: &str, caller: &str, bucket| (program.to_owned(), caller.to_owned(), bucket);
        assert_eq!(
            rows,
            vec![
                row("(exited)", "other", "other"),
                row("cargo", "ob check", "check"),
                row("git", "claude", "agent"),
                row("ob", "claude", "agent"),
                row("tmux", "other", "other"),
            ]
        );
    }

    #[test]
    fn a_drain_folds_the_long_tail_into_its_buckets() {
        let mut tally = Tally::default();
        for index in 0..MAX_ROWS + 3 {
            tally.add(Key {
                program: format!("p{index:03}"),
                word: "",
                caller: String::new(),
                bucket: Bucket::Other,
            });
        }
        let rows = tally.drain();
        let last = rows
            .last()
            .map(|(key, count)| (key.program.as_str(), *count));

        assert_eq!((rows.len(), last), (MAX_ROWS + 1, Some((FOLDED, 3))));
    }

    #[test]
    fn every_command_an_agent_calls_is_a_known_word() {
        let tools = include_str!("../../../proto/native-tools.json");
        let unknown: Vec<&str> = tools
            .split("\"cli\": [")
            .skip(1)
            .filter_map(|rest| rest.split('"').nth(1))
            .filter(|first| !OB_WORDS.contains(first))
            .collect();

        assert_eq!(unknown, Vec::<&str>::new());
    }
}
