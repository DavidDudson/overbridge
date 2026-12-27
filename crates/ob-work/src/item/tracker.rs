//! Keep the tracker in step with what workspaces claim: a claimed issue is assigned to the user.

use std::collections::BTreeMap;
use std::path::Path;

use ob_automation::Note;
use ob_cli::gh_facts;
use ob_cli::worklist_values::Values;
use ob_cli::{Env, GitCli};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::pm::{Cli, Proc, Provider, Settings};

/// How long a claim whose write failed waits before the next try.
const RETRY_MS: u64 = 60 * 60 * 1000;

/// What overbridge did for one claim, kept in `<meta>/tracker.json`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Entry {
    /// overbridge added the assignee, so it may take it off again.
    assigned_by_us: bool,
    /// The write failed; try again from this time.
    #[serde(skip_serializing_if = "Option::is_none")]
    retry_at: Option<u64>,
}

type Ledger = BTreeMap<String, Entry>;

/// A repo a workspace holds on a branch.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Claim {
    ws: String,
    repo: String,
    branch: String,
}

/// A claim whose repo asks for its issue to be assigned.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Wanted {
    claim: Claim,
    id: String,
}

impl Wanted {
    fn key(&self) -> String {
        format!("{}/{}#{}", self.claim.ws, self.claim.repo, self.id)
    }
}

/// The issue a write changed, for the caller to drop from the GitHub cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub repo: String,
    pub number: String,
}

/// The claims of every workspace that does its own work: admin, review, iceboxed and leaving ones are skipped.
fn claims(state: &Value) -> impl Iterator<Item = Claim> {
    state
        .get("workspaces")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(_, record)| {
            ["admin", "review", "iceboxed", "removing"]
                .iter()
                .all(|flag| {
                    matches!(
                        record.get(*flag),
                        None | Some(Value::Null | Value::Bool(false))
                    )
                })
        })
        .flat_map(|(ws, record)| {
            record
                .get("repos")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .filter_map(move |(repo, held)| {
                    Some(Claim {
                        ws: ws.clone(),
                        repo: repo.clone(),
                        branch: held
                            .get("branch")
                            .and_then(Value::as_str)
                            .filter(|name| !name.is_empty())?
                            .to_owned(),
                    })
                })
        })
}

/// The next ledger: `assign` runs once per claim (again after a failure's wait), and a claim that is gone is forgotten.
fn advance(
    wanted: &[Wanted],
    ledger: &Ledger,
    now_ms: u64,
    mut assign: impl FnMut(&Wanted) -> Option<bool>,
) -> Ledger {
    wanted
        .iter()
        .map(|item| {
            let key = item.key();
            let entry = match ledger.get(&key) {
                Some(done) if done.retry_at.is_none_or(|at| now_ms < at) => *done,
                _ => {
                    let answer = assign(item);

                    Entry {
                        assigned_by_us: answer == Some(true),
                        retry_at: answer.is_none().then(|| now_ms.saturating_add(RETRY_MS)),
                    }
                }
            };

            (key, entry)
        })
        .collect()
}

/// The claim's item, when its repo's resolved config turns assignment on.
fn wanted(env: &Env, claim: Claim) -> Option<(Wanted, Value)> {
    let dir = env.root.join(&claim.ws).join(&claim.repo);
    let config = dir
        .is_dir()
        .then(|| ob_cli::config_get::resolve(env, &GitCli, Some(&dir.to_string_lossy())))
        .flatten()?;
    let block = config.get("projectManagement")?;

    if block.pointer("/sync/assign") != Some(&Value::Bool(true)) {
        return None;
    }
    let id = ob_ws::item_id_of(Some(block), Some(&claim.branch));

    (!id.is_empty()).then(|| (Wanted { claim, id }, block.clone()))
}

fn assign(
    cli: &dyn Cli,
    block: &Value,
    item: &Wanted,
    login: impl FnOnce() -> Option<String>,
) -> Result<Option<String>, String> {
    let settings = Settings::from_json(block).ok_or("project-management names no tracker")?;
    let provider = Provider::new(settings, cli).map_err(|refusal| refusal.0)?;
    let login = login().ok_or("cannot read your GitHub login")?;

    provider
        .assign_issue(&item.id, &login)
        .map_err(|refusal| refusal.0)
}

/// Assign every newly claimed issue of the root at `root`. Every write and failure goes to the automation log.
#[must_use]
pub fn sync_tracker(root: &Path, now_ms: u64) -> Vec<Written> {
    let env = Env {
        root: root.to_path_buf(),
        cwd: root.to_path_buf(),
        name: None,
    };
    let meta = env.meta();
    let read = |name: &str| std::fs::read_to_string(meta.join(name)).ok();
    let Some(state) = read("state.json").and_then(|text| serde_json::from_str::<Value>(&text).ok())
    else {
        return Vec::new();
    };
    let ledger: Ledger = read("tracker.json")
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let (wanted, blocks): (Vec<_>, Vec<_>) = claims(&state)
        .filter_map(|claim| wanted(&env, claim))
        .unzip();
    let log = ob_cli::automation_log(root, &meta);
    let mut written = Vec::new();
    let next = advance(&wanted, &ledger, now_ms, |item| {
        let block = wanted
            .iter()
            .position(|other| other == item)
            .and_then(|at| blocks.get(at))?;
        let dir = env.root.join(&item.claim.ws).join(&item.claim.repo);
        let proc = Proc(&dir);
        let login = || {
            gh_facts::login(
                &Values::new(&meta),
                &|key: &str| std::env::var(key).ok(),
                i64::try_from(now_ms).unwrap_or(i64::MAX),
                |args| {
                    let said = proc.run("gh", args);
                    said.ok.then_some(said.stdout)
                },
            )
        };
        let target = format!("#{}", item.id);
        let note = |note: Note<'_>| {
            log.note(
                &note
                    .ws(&item.claim.ws)
                    .repo(&item.claim.repo)
                    .target(&target),
            );
        };

        match assign(&proc, block, item, login) {
            Ok(Some(repo)) => {
                note(Note::done(("tracker", "assign"), "a workspace claimed it"));
                written.push(Written {
                    repo,
                    number: item.id.clone(),
                });
                Some(true)
            }
            Ok(None) => Some(false),
            Err(why) => {
                note(Note::idle(("tracker", "assign"), &why));
                None
            }
        }
    });

    if next != ledger
        && let Err(err) = ob_fs::write_json(&meta.join("tracker.json"), &next)
    {
        log.note(&Note::idle(("tracker", "assign"), &err.to_string()));
    }

    written
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    fn wanted_item() -> Wanted {
        Wanted {
            claim: Claim {
                ws: "w".into(),
                repo: "app".into(),
                branch: "7-fix".into(),
            },
            id: "7".into(),
        }
    }

    fn entry(assigned_by_us: bool, retry_at: Option<u64>) -> Entry {
        Entry {
            assigned_by_us,
            retry_at,
        }
    }

    #[rstest]
    #[case::new_claim(None, Some(true), 1, entry(true, None))]
    #[case::already_held(None, Some(false), 1, entry(false, None))]
    #[case::failure_waits_an_hour(None, None, 1, entry(false, Some(3_601_000)))]
    #[case::done_is_left_alone(Some(entry(false, None)), Some(true), 0, entry(false, None))]
    #[case::waiting(
        Some(entry(false, Some(2_000))),
        Some(true),
        0,
        entry(false, Some(2_000))
    )]
    #[case::wait_over(Some(entry(false, Some(1_000))), Some(true), 1, entry(true, None))]
    fn a_claim_is_assigned_once(
        #[case] before: Option<Entry>,
        #[case] answer: Option<bool>,
        #[case] calls: usize,
        #[case] after: Entry,
    ) {
        let ledger: Ledger = before
            .into_iter()
            .map(|held| ("w/app#7".to_owned(), held))
            .collect();
        let mut asked = 0_usize;

        let next = advance(&[wanted_item()], &ledger, 1_000, |_| {
            asked = asked.saturating_add(1);
            answer
        });

        assert_eq!((asked, next.get("w/app#7")), (calls, Some(&after)));
    }

    #[test]
    fn a_released_claim_is_forgotten() {
        let ledger = Ledger::from([("w/app#7".to_owned(), entry(true, None))]);

        assert_eq!(advance(&[], &ledger, 0, |_| None), Ledger::new());
    }

    #[test]
    fn only_working_workspaces_claim() {
        let state = json!({"workspaces": {
            "a": {"repos": {"app": {"branch": "7-fix"}, "lib": {}}},
            "b": {"admin": true, "repos": {"app": {"branch": "8-x"}}},
            "c": {"review": {"pr": 1}, "repos": {"app": {"branch": "9-x"}}},
            "d": {"iceboxed": "2026-01-01", "repos": {"app": {"branch": "10-x"}}},
        }});

        let held: Vec<_> = claims(&state)
            .map(|claim| (claim.ws, claim.branch))
            .collect();

        assert_eq!(held, [("a".to_owned(), "7-fix".to_owned())]);
    }
}
