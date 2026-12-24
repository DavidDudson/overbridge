//! What the readers find for one workspace before its card is built (`workspaceEntry`, `cacheFields`, `recordFields`, `cleanupText` and
//! `iceboxHint` of `src/sidebar.ts`, `src/icebox-suggest.ts` and `src/cleanup-mark.ts`).

use std::collections::{BTreeMap, HashMap};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use ob_sidebar::{
    CardFacts, FileText, HeadTarget, IdleFacts, MarkRepo, ReviewRecord, asleep_workspaces,
    head_target, icebox_hint, mark_live, mark_text, parse_held, parse_local_review, read_top_cache,
    ref_sha, review_line, review_note, stuck_workspaces,
};
use serde_json::Value;

/// The clock, in epoch milliseconds.
type Clock<'a> = dyn Fn() -> f64 + 'a;
/// When a worktree's HEAD was committed, in epoch milliseconds.
type HeadTime<'a> = dyn Fn(&Path) -> Option<f64> + 'a;
/// The smallest `icebox.idle-days` among a workspace's repos.
type IdleDays<'a> = dyn Fn(&str) -> Option<f64> + 'a;

/// What the facts read beyond the files under `<meta>`.
pub struct Inputs<'a> {
    pub now_ms: Box<Clock<'a>>,
    pub head_time: Box<HeadTime<'a>>,
    pub idle_days: Box<IdleDays<'a>>,
}

impl std::fmt::Debug for Inputs<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Inputs").finish_non_exhaustive()
    }
}

/// Reads the facts of every workspace under one meta folder and one workspaces root.
pub struct CardFactsReader<'a> {
    meta: PathBuf,
    root: PathBuf,
    inputs: Inputs<'a>,
}

impl std::fmt::Debug for CardFactsReader<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("CardFactsReader")
            .field("meta", &self.meta)
            .finish_non_exhaustive()
    }
}

fn text_in(path: &Path) -> FileText {
    match std::fs::read_to_string(path) {
        Ok(text) => FileText::Text(text),
        Err(why) if why.kind() == ErrorKind::NotFound => FileText::Missing,
        Err(why) => FileText::Unreadable(why.to_string()),
    }
}

fn json_at(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// `count` as a whole number, none when it is not one that fits.
fn whole(count: f64) -> Option<u64> {
    format!("{:.0}", count.max(0.0)).parse().ok()
}

fn strings_of(map: &Value, key: &str) -> Vec<String> {
    map.get(key)
        .and_then(Value::as_array)
        .map_or_default(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect()
        })
}

/// HEAD of the worktree at `tree` from its git files, with no process; none when anything is unreadable.
pub(crate) fn head_sha(tree: &Path) -> Option<String> {
    let pointer = std::fs::read_to_string(tree.join(".git")).ok()?;
    let gitdir = tree.join(pointer.trim().strip_prefix("gitdir:")?.trim());
    let head = std::fs::read_to_string(gitdir.join("HEAD")).ok()?;

    match head_target(&head)? {
        HeadTarget::Sha(sha) => Some(sha),
        HeadTarget::Ref(name) => {
            let common = std::fs::read_to_string(gitdir.join("commondir"))
                .map_or_else(|_| gitdir.clone(), |text| gitdir.join(text.trim()));
            let loose = std::fs::read_to_string(common.join(&name)).ok();
            let packed = std::fs::read_to_string(common.join("packed-refs")).ok();

            ref_sha(&name, loose.as_deref(), packed.as_deref())
        }
    }
}

impl<'a> CardFactsReader<'a> {
    #[must_use]
    pub const fn new(meta: PathBuf, root: PathBuf, inputs: Inputs<'a>) -> Self {
        Self { meta, root, inputs }
    }

    fn repos_of(record: &Value) -> Vec<(String, bool)> {
        record
            .get("repos")
            .and_then(Value::as_object)
            .map_or_default(|repos| {
                repos
                    .iter()
                    .map(|(repo, claim)| {
                        (
                            repo.clone(),
                            claim.get("pr").is_some_and(|pr| !pr.is_null()),
                        )
                    })
                    .collect()
            })
    }

    /// Whether a mark's heads still describe the workspace: every repo it names is still at that commit with no PR.
    fn live(&self, ws: &str, record: &Value, mark: &Value) -> bool {
        let heads: BTreeMap<String, String> = mark
            .get("heads")
            .and_then(Value::as_object)
            .map_or_default(|named| {
                named
                    .iter()
                    .filter_map(|(repo, sha)| Some((repo.clone(), sha.as_str()?.to_owned())))
                    .collect()
            });
        let repos: HashMap<String, MarkRepo> = Self::repos_of(record)
            .into_iter()
            .map(|(repo, pr)| {
                (
                    repo.clone(),
                    MarkRepo {
                        sha: head_sha(&self.root.join(ws).join(&repo)),
                        pr,
                    },
                )
            })
            .collect();

        mark_live(&heads, &repos)
    }

    fn cleanup(&self, ws: &str, record: &Value) -> Option<String> {
        let Some(mark) = record.get("cleanup") else {
            return record
                .get("markedForRemoval")
                .and_then(|marked| marked.get("cause"))
                .and_then(Value::as_str)
                .map(|cause| format!("marked for removal: {cause}"));
        };

        self.live(ws, record, mark).then(|| {
            mark_text(
                mark.get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
                &strings_of(mark, "items"),
            )
        })
    }

    fn local_review(&self, ws: &str, record: &Value) -> Option<String> {
        let mark = record.get("localReview")?;

        self.live(ws, record, mark).then(|| {
            mark.get("summary")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        })
    }

    fn review_line(&self, ws: &str, record: &Value) -> Option<String> {
        let review = record.get("review")?;
        let record = ReviewRecord {
            slug: review.get("slug")?.as_str()?.to_owned(),
            pr: review.get("pr")?.as_u64()?,
            status: review.get("status")?.as_str()?.to_owned(),
        };
        let held =
            std::fs::read_to_string(self.meta.join("review-held").join(format!("{ws}.json")))
                .ok()
                .and_then(|raw| parse_held(&raw));

        Some(review_line(&record, held))
    }

    /// `draft PRs idle 3d · icebox?` once every PR is a draft and the last activity is old enough.
    fn idle_hint(&self, ws: &str, record: &Value, cache: &Value, now: f64) -> Option<String> {
        if cache.get("draftOnly").and_then(Value::as_bool) != Some(true) {
            return None;
        }

        let mut activity: Vec<Option<f64>> = Self::repos_of(record)
            .iter()
            .map(|(repo, _)| (self.inputs.head_time)(&self.root.join(ws).join(repo)))
            .collect();

        activity.push(cache.get("prActiveAt").and_then(Value::as_f64));
        activity.push(
            json_at(&self.meta.join("agent").join(format!("{ws}.json")))
                .and_then(|agent| agent.get("at").and_then(Value::as_f64)),
        );

        icebox_hint(&IdleFacts {
            idle_days: (self.inputs.idle_days)(ws),
            draft_only: Some(true),
            activity_ms: activity,
            now,
        })
    }

    /// The facts of `ws`, whose state record is `record`.
    #[must_use]
    pub fn facts(&self, ws: &str, record: &Value) -> CardFacts {
        let now = (self.inputs.now_ms)();
        let file = text_in(&self.meta.join("top").join(format!("{ws}.json")));
        let (cache, cache_fault) = read_top_cache(&file);
        let raw = match &file {
            FileText::Text(text) if cache_fault.is_none() => {
                serde_json::from_str::<Value>(text).unwrap_or(Value::Null)
            }
            FileText::Text(_) | FileText::Missing | FileText::Unreadable(_) => Value::Null,
        };
        let progress = (cache_fault.is_none())
            .then(|| json_at(&self.meta.join("progress").join(format!("{ws}.json"))))
            .flatten();
        let review = progress
            .as_ref()
            .and_then(parse_local_review)
            .and_then(|found| {
                Some((
                    found.at,
                    whole(found.findings)?,
                    found.fixed.and_then(whole),
                ))
            });
        let text = |key: &str| {
            record
                .get(key)
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        };

        CardFacts {
            idle_hint: if cache_fault.is_some() {
                None
            } else {
                self.idle_hint(ws, record, &raw, now)
            },
            cache_fault,
            cache,
            admin: record.get("admin").is_some_and(|admin| !admin.is_null()),
            review_line: self.review_line(ws, record),
            tasks: record
                .get("tasks")
                .and_then(Value::as_array)
                .and_then(|rows| ob_task::counts_of(rows))
                .map(|counts| ob_task::counts_text(&counts)),
            now_ms: now,
            local_note: review_note(review, now),
            remove_error: text("removeError"),
            removal_blocked: text("removalBlocked"),
            cleanup: self.cleanup(ws, record),
            local_review: self.local_review(ws, record),
            priority_stuck: json_at(&self.meta.join("cpu-priority.json"))
                .is_some_and(|report| stuck_workspaces(&report).contains(ws)),
            asleep: json_at(&self.meta.join("pressure.json"))
                .is_some_and(|state| asleep_workspaces(&state).contains(ws)),
        }
    }
}
