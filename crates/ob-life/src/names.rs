//! Workspace names are used once: one that any workspace holds or held, or that names a branch, goes to no new workspace.

use std::collections::BTreeSet;
use std::hash::{BuildHasher as _, RandomState};
use std::io::Write as _;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use ob_fs::{LockPolicy, StateLock, SystemPace};
use ob_git::bare_path;
use ob_spawn::capture;
use serde_json::{Map, Value};

use crate::Ctx;
use crate::add::read_repos;
use crate::failure::Failure;
use crate::order::is_removing;
use crate::state::read_state_value;

/// The file in the meta folder listing every name a workspace has had, one a line.
const LEDGER: &str = "ws-names";
const LIMIT: Duration = Duration::from_secs(60);

/// Add `name` to the ledger of used names.
pub(crate) fn remember(meta: &Path, name: &str) -> std::io::Result<()> {
    let _held = lock(meta)?;

    if used_before(meta, name)? {
        return Ok(());
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(meta.join(LEDGER))?;

    // one write, so two removals cannot interleave their lines
    file.write_all(format!("{name}\n").as_bytes())
}

/// Take back the name of a workspace whose creation was rolled back.
pub(crate) fn forget(meta: &Path, name: &str) -> std::io::Result<()> {
    let _held = lock(meta)?;
    let ledger = meta.join(LEDGER);
    let text = std::fs::read_to_string(&ledger)?;
    let kept: String = text
        .lines()
        .filter(|line| *line != name)
        .flat_map(|line| [line, "\n"])
        .collect();

    ob_fs::write_atomic(&ledger, kept.as_bytes())
        .map_err(|fault| std::io::Error::other(fault.to_string()))
}

/// Held while the ledger is read and written back, so no append is lost.
fn lock(meta: &Path) -> std::io::Result<StateLock> {
    StateLock::acquire(
        &meta.join("ws-names.lock"),
        LockPolicy::default(),
        &SystemPace,
    )
    .map_err(|fault| std::io::Error::other(fault.to_string()))
}

/// Whether a workspace had `name`: the ledger lists it, or it left a history file from before the ledger.
pub(crate) fn used_before(meta: &Path, name: &str) -> std::io::Result<bool> {
    let listed = match std::fs::read_to_string(meta.join(LEDGER)) {
        Ok(text) => text.lines().any(|line| line == name),
        Err(fault) if fault.kind() == std::io::ErrorKind::NotFound => false,
        Err(fault) => return Err(fault),
    };

    Ok(listed || meta.join("history").join(format!("{name}.jsonl")).exists())
}

/// The branch names a registered repo holds, locally or on origin.
fn branches(root: &Path) -> Result<BTreeSet<String>, Failure> {
    let mut found = BTreeSet::new();

    for spec in read_repos(root)? {
        let bare = bare_path(root, &spec.name);

        if !bare.exists() {
            continue;
        }
        let mut list = Command::new("git");

        list.arg("-C").arg(&bare).args([
            "for-each-ref",
            "--format=%(refname)",
            "refs/heads",
            "refs/remotes/origin",
        ]);
        let cannot =
            |why: String| Failure::say(format!("{}: cannot list its branches: {why}", spec.name));
        let done = capture(&mut list, LIMIT).map_err(|fault| cannot(fault.to_string()))?;

        if !done.success {
            return Err(cannot(done.stderr.trim().to_owned()));
        }

        found.extend(done.stdout.lines().filter_map(|line| {
            line.strip_prefix("refs/heads/")
                .or_else(|| line.strip_prefix("refs/remotes/origin/"))
                .map(str::to_owned)
        }));
    }

    Ok(found)
}

/// Whether `name` is spent: a workspace holds or held it, its folder is there, or a branch is named `name` or `task/name`.
pub(crate) fn is_taken(ctx: &Ctx<'_>, name: &str) -> Result<bool, Failure> {
    let listed = read_state_value(ctx)?.is_some_and(|state| {
        state
            .get("workspaces")
            .and_then(|all| all.get(name))
            .is_some()
    });

    let used = used_before(&ctx.env.meta(), name)
        .map_err(|fault| Failure::say(format!("cannot read the used names: {fault}")))?;

    if listed || used || ctx.env.root.join(name).exists() {
        return Ok(true);
    }
    let held = branches(&ctx.env.root)?;

    Ok(held.contains(name) || held.contains(&format!("task/{name}")))
}

/// The hex digits of the suffix a taken name gets.
const SUFFIX: usize = 4;

/// `base`, then `base` with a random suffix, over and over.
pub(crate) fn candidates(base: &str) -> impl Iterator<Item = String> + '_ {
    std::iter::once(base.to_owned()).chain(std::iter::repeat_with(move || {
        format!("{base}-{}", suffix())
    }))
}

fn suffix() -> String {
    // every `RandomState` is seeded afresh
    let random = RandomState::new().hash_one(0_u8) & 0xffff;

    format!("{random:0SUFFIX$x}")
}

/// `name` without the suffix a taken name gets. Try the name itself first: a number can look like a suffix.
pub(crate) fn unsuffixed(name: &str) -> &str {
    name.rsplit_once('-')
        .filter(|(_base, end)| {
            end.len() == SUFFIX && end.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
        .map_or(name, |(base, _end)| base)
}

/// The first of [`candidates`] that is not taken.
pub(crate) fn free_name(ctx: &Ctx<'_>, base: &str) -> Result<String, Failure> {
    for name in candidates(base) {
        if !is_taken(ctx, &name)? {
            return Ok(name);
        }
    }

    Err(Failure::say(format!("no free name for '{base}'")))
}

/// What a `start` is after: a claim on `repo`'s `branch`, made for `topic`; `same` tells whether another branch is that work too.
#[derive(Clone, Copy)]
pub(crate) struct Wanted<'ask> {
    pub repo: &'ask str,
    pub branch: &'ask str,
    pub topic: &'ask str,
    pub same: &'ask dyn Fn(&str) -> bool,
}

/// Whether the live workspace `record` already has the claim `wanted`: that branch, or one of the same work in a workspace made
/// for its topic, which may also be still building it.
pub(crate) fn holds_claim(record: &Map<String, Value>, wanted: Wanted<'_>, now_ms: u64) -> bool {
    if is_removing(record, now_ms) {
        return false;
    }
    let ours = record.get("topic").and_then(Value::as_str) == Some(wanted.topic);

    record
        .get("repos")
        .and_then(|repos| repos.get(wanted.repo))
        .and_then(|claim| claim.get("branch"))
        .and_then(Value::as_str)
        .map_or(ours, |held| {
            held == wanted.branch || (ours && (wanted.same)(held))
        })
}

/// The workspace made for `wanted`'s topic that still has its claim, whatever it is named.
pub(crate) fn working_on(state: &Value, wanted: Wanted<'_>, now_ms: u64) -> Option<String> {
    state
        .get("workspaces")?
        .as_object()?
        .iter()
        .find(|(_name, record)| {
            record.as_object().is_some_and(|fields| {
                fields.get("topic").and_then(Value::as_str) == Some(wanted.topic)
                    && holds_claim(fields, wanted, now_ms)
            })
        })
        .map(|(name, _record)| name.clone())
}

#[cfg(test)]
mod tests {
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    #[rstest]
    #[case::same_claim(json!({"repos": {"app": {"branch": "task/a"}}}), true)]
    #[case::other_claim(json!({"topic": "t", "repos": {"app": {"branch": "other"}}}), false)]
    #[case::same_work(json!({"topic": "t", "repos": {"app": {"branch": "same"}}}), true)]
    #[case::same_work_other_topic(json!({"topic": "u", "repos": {"app": {"branch": "same"}}}), false)]
    #[case::being_built(json!({"topic": "t", "repos": {}}), true)]
    #[case::empty_workspace(json!({"repos": {}}), false)]
    #[case::removing(json!({"removing": {"since": "2100-01-01T00:00:00Z"}, "repos": {"app": {"branch": "task/a"}}}), false)]
    fn only_the_same_claim_is_reused(#[case] record: Value, #[case] want: bool) {
        let record = record.as_object().cloned().unwrap_or_default();

        let wanted = Wanted {
            repo: "app",
            branch: "task/a",
            topic: "t",
            same: &|held| held == "same",
        };

        assert_eq!(holds_claim(&record, wanted, 1_800_000_000_000), want);
    }

    #[rstest]
    #[case::suffixed("gh-app-5-3f9a", "gh-app-5")]
    #[case::item_number("gh-app-5", "gh-app-5")]
    #[case::not_hex("spike-next", "spike-next")]
    fn only_a_suffix_is_stripped(#[case] name: &str, #[case] want: &str) {
        assert_eq!(unsuffixed(name), want);
    }

    #[test]
    fn the_plain_name_comes_first_then_suffixed_ones() {
        let names: Vec<String> = candidates("spike").take(3).collect();

        assert_eq!(names[0], "spike");
        assert!(
            names[1..]
                .iter()
                .all(|name| unsuffixed(name) == "spike" && name != "spike")
        );
    }

    #[test]
    fn an_unreadable_ledger_is_not_an_unused_name() {
        let meta = tempfile::tempdir().expect("temp dir");

        std::fs::create_dir_all(meta.path().join(LEDGER)).expect("mkdir");
        used_before(meta.path(), "w1").expect_err("unreadable");
    }

    #[test]
    fn a_remembered_name_stays_used() {
        let meta = tempfile::tempdir().expect("temp dir");

        assert!(!used_before(meta.path(), "w1").expect("read"));
        remember(meta.path(), "w1").expect("write");
        assert!(used_before(meta.path(), "w1").expect("read"));
        assert!(!used_before(meta.path(), "w").expect("read"));
        forget(meta.path(), "w1").expect("write");
        assert!(!used_before(meta.path(), "w1").expect("read"));
    }
}
