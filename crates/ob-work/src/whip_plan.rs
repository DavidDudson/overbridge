//! `overbridge whip plan [--json] [--draft-hold-hours N]`: each workspace's verdict and findings from state
//! claims, git and one cached `pr-state` read per repo.
//!
//! The `whip` skill matches Claude sessions and sends messages.

use std::collections::BTreeSet;
use std::path::Path;

use ob_cli::stack::{containing, read_stacks};
use ob_cli::{Env, GitCli, natural};
use ob_forge::Forge;
use ob_proto::state_view::StateError;
use serde_json::{Map, Value, json};

use crate::git::{AheadGit, GitProc};
use crate::prs_triage::held_of;
use crate::{Exit, Io, Server};

/// Hours a draft may sit unpushed before its conflicts, red CI and lag behind the base wait (the root `watch.draft-hold-hours`).
const DEFAULT_HOLD_HOURS: i64 = 24;

const USAGE: &str = "usage: overbridge whip plan [--json] [--draft-hold-hours N]";

/// What the cached `pr-state` read says about one PR.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PrFact {
    pub number: u64,
    pub state: String,
    pub draft: bool,
    pub mergeable: String,
    pub merge_state: String,
    pub review: String,
    pub checks: String,
    pub unresolved: u64,
}

impl PrFact {
    fn open(&self) -> bool {
        self.state == "OPEN"
    }

    fn conflicts(&self) -> bool {
        self.mergeable == "CONFLICTING" || self.merge_state == "DIRTY"
    }

    fn red(&self) -> bool {
        matches!(self.checks.as_str(), "FAILURE" | "ERROR")
    }

    fn running(&self) -> bool {
        matches!(self.checks.as_str(), "PENDING" | "EXPECTED")
    }

    fn feedback(&self) -> bool {
        self.review == "CHANGES_REQUESTED" || self.unresolved > 0
    }

    fn ready(&self) -> bool {
        !self.draft
            && self.mergeable == "MERGEABLE"
            && matches!(self.merge_state.as_str(), "CLEAN" | "HAS_HOOKS")
            && !self.red()
            && !self.running()
            && !self.feedback()
    }
}

/// One repo claim of a workspace, with what git and GitHub said about it.
#[derive(Debug, Clone, Default)]
pub(crate) struct ClaimFact {
    pub repo: String,
    /// The claimed branch; empty for a detached or unclaimed worktree.
    pub branch: String,
    pub on_default: bool,
    pub dirty: bool,
    /// Commits on HEAD that the default branch lacks.
    pub ahead: u64,
    /// Commits not pushed (all of them when there is no upstream).
    pub unpushed: u64,
    /// Whether the held draft rule applies: the head commit is older than the hold.
    pub draft_held: bool,
    /// Every PR of the claim (its own, and each layer of its stack).
    pub prs: Vec<PrFact>,
}

/// One workspace as the state file and its worktrees describe it.
#[derive(Debug, Clone, Default)]
pub(crate) struct WsFact {
    pub name: String,
    pub agent: String,
    /// How it is held, none for one that is not.
    pub held: Option<&'static str>,
    pub proposals: u64,
    pub claims: Vec<ClaimFact>,
}

/// The decision for one workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Verdict {
    /// True when the workspace has something outstanding to continue.
    pub send: bool,
    /// Why it is skipped, or for a sent one the qualifier ("held draft"); empty otherwise.
    pub reason: String,
    pub lines: Vec<String>,
}

fn claim_lines(claim: &ClaimFact) -> Vec<String> {
    let open: Vec<&PrFact> = claim.prs.iter().filter(|pr| pr.open()).collect();
    let waits = |pr: &PrFact| pr.draft && claim.draft_held;
    let mut lines = Vec::new();

    lines.extend(
        open.iter()
            .filter(|pr| pr.draft && !waits(pr))
            .map(|pr| format!("PR #{} is still a draft", pr.number)),
    );
    lines.extend(
        open.iter()
            .filter(|pr| pr.conflicts() && !waits(pr))
            .map(|pr| format!("PR #{} conflicts with the default branch", pr.number)),
    );
    lines.extend(open.iter().filter(|pr| pr.feedback()).map(|pr| {
        format!(
            "PR #{} has review feedback newer than the last push",
            pr.number
        )
    }));
    lines.extend(
        open.iter()
            .filter(|pr| pr.merge_state == "BEHIND" && !waits(pr))
            .map(|pr| format!("PR #{} is behind the default branch", pr.number)),
    );
    lines.extend(
        open.iter()
            .filter(|pr| pr.red() && !waits(pr))
            .map(|pr| format!("PR #{} has a red build", pr.number)),
    );

    if claim.dirty {
        lines.push(format!("uncommitted changes in {}", claim.repo));
    }
    let shipped = !claim.prs.is_empty();

    if open.is_empty() && !claim.on_default && !claim.branch.is_empty() {
        if claim.ahead > 0 || claim.unpushed > 0 {
            if !claim.prs.iter().any(|pr| pr.state == "MERGED") || claim.unpushed > 0 {
                lines.push(format!("commits on {} with no PR", claim.branch));
            }
        } else if !shipped {
            lines.push(format!("item not yet shipped on {}", claim.branch));
        }
    }

    lines
}

/// Why a claim with nothing to send is skipped.
fn claim_skip(claim: &ClaimFact) -> &'static str {
    let open: Vec<&PrFact> = claim.prs.iter().filter(|pr| pr.open()).collect();

    if claim.branch.is_empty() {
        "detached, no claim"
    } else if claim.on_default {
        "on main, no changes"
    } else if open.is_empty() {
        "merged"
    } else if open.iter().any(|pr| pr.draft && claim.draft_held) {
        "held draft"
    } else if open
        .iter()
        .any(|pr| pr.mergeable == "UNKNOWN" || pr.merge_state == "UNKNOWN")
    {
        "pending (UNKNOWN)"
    } else if open.iter().any(|pr| pr.running()) {
        "CI running"
    } else if open.iter().all(|pr| pr.ready()) {
        "mergeable, awaiting merge"
    } else {
        "pending (blocked)"
    }
}

/// The verdict for `ws`: lines in the order the skill says them; a workspace with open proposals is never skipped.
pub(crate) fn judge(ws: &WsFact) -> Verdict {
    let mut lines: Vec<String> = Vec::new();

    if ws.proposals > 0 {
        let noun = if ws.proposals == 1 {
            "proposal"
        } else {
            "proposals"
        };
        lines.push(format!(
            "{} {noun} still wait on the user. Call propose_review to reopen the review pane. Then follow propose-changes. The user can press R on the card to open it",
            ws.proposals
        ));
    }
    lines.extend(ws.claims.iter().flat_map(claim_lines));
    let held = ws
        .claims
        .iter()
        .any(|claim| claim.draft_held && claim.prs.iter().any(|pr| pr.open() && pr.draft));

    if lines.is_empty() {
        let mut reasons: Vec<&str> = ws.claims.iter().map(claim_skip).collect();

        reasons.dedup();
        let reason = match ws.held {
            Some(held) => held.to_owned(),
            None if reasons.is_empty() => "detached, no claim".to_owned(),
            None => reasons.join("; "),
        };

        return Verdict {
            send: false,
            reason,
            lines,
        };
    }

    Verdict {
        send: true,
        reason: if held {
            "held draft".to_owned()
        } else {
            String::new()
        },
        lines,
    }
}

fn verdict_json(ws: &WsFact, verdict: &Verdict) -> Value {
    let prs: BTreeSet<u64> = ws
        .claims
        .iter()
        .flat_map(|claim| claim.prs.iter().map(|pr| pr.number))
        .collect();
    let mut row = Map::new();

    for (key, value) in [
        ("ws", json!(ws.name)),
        ("agent", json!(ws.agent)),
        ("send", json!(verdict.send)),
        ("reason", json!(verdict.reason)),
        ("lines", json!(verdict.lines)),
        ("proposals", json!(ws.proposals)),
        ("prs", json!(prs)),
    ] {
        row.insert(key.to_owned(), value);
    }

    Value::Object(row)
}

/// `whip plan`'s text for `facts`.
pub(crate) fn render(facts: &[WsFact], json_out: bool) -> String {
    let judged: Vec<(&WsFact, Verdict)> = facts.iter().map(|ws| (ws, judge(ws))).collect();

    if json_out {
        let rows: Vec<Value> = judged
            .iter()
            .map(|(ws, verdict)| verdict_json(ws, verdict))
            .collect();

        return format!(
            "{}\n",
            serde_json::to_string_pretty(&rows).unwrap_or_default()
        );
    }
    let cells: Vec<Vec<String>> = judged
        .iter()
        .map(|(ws, verdict)| {
            vec![
                ws.name.clone(),
                if verdict.send { "send" } else { "skip" }.to_owned(),
                if verdict.send {
                    verdict.lines.join("; ")
                } else {
                    verdict.reason.clone()
                },
            ]
        })
        .collect();

    ob_cli::table::render(&["ws", "verdict", "findings"], &cells)
}

fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// The PRs a `gh pr-state --json` answer holds; a row that is an error is left out.
pub(crate) fn prs_from(answer: &str) -> Vec<PrFact> {
    let Ok(Value::Array(rows)) = serde_json::from_str::<Value>(answer) else {
        return Vec::new();
    };

    rows.iter()
        .filter_map(|row| {
            Some(PrFact {
                number: row.get("number").and_then(Value::as_u64)?,
                state: row.get("state").and_then(Value::as_str)?.to_owned(),
                draft: row.get("isDraft").and_then(Value::as_bool) == Some(true),
                mergeable: text(row, "mergeable").to_owned(),
                merge_state: text(row, "mergeStateStatus").to_owned(),
                review: text(row, "reviewDecision").to_owned(),
                checks: text(row, "checks").to_owned(),
                unresolved: row.get("unresolved").and_then(Value::as_u64).unwrap_or(0),
            })
        })
        .collect()
}

/// Open proposals of `ws` (pending or asked to change), from `<meta>/propose/<ws>.json`.
fn open_proposals(env: &Env, ws: &str) -> u64 {
    let batch = std::fs::read_to_string(env.meta().join("propose").join(format!("{ws}.json")))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let count = batch
        .as_ref()
        .and_then(|doc| doc.get("proposals"))
        .and_then(Value::as_array)
        .map_or(0, |list| {
            list.iter()
                .filter(|item| matches!(text(item, "status"), "pending" | "changed"))
                .count()
        });

    u64::try_from(count).unwrap_or(0)
}

fn count(git: &dyn AheadGit, wt: &Path, range: &str) -> u64 {
    git.out(wt, &["rev-list", "--count", range])
        .and_then(|text| text.parse().ok())
        .unwrap_or(0)
}

fn pr_facts(
    env: &Env,
    (server, forge): (&dyn Server, Forge),
    wt: &Path,
    numbers: &BTreeSet<u64>,
    now_ms: u64,
) -> Vec<PrFact> {
    let Some(slug) = crate::gh::slug_of_dir(wt).filter(|_| !numbers.is_empty()) else {
        return Vec::new();
    };
    let mut args: Vec<String> = vec!["pr-state".to_owned()];

    args.extend(numbers.iter().map(u64::to_string));
    args.extend(["--repo".to_owned(), slug, "--json".to_owned()]);
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut io = Io {
        now_ms,
        out: &mut out,
        err: &mut err,
    };

    match crate::gh::run(env, &GitCli, (server, forge), &words, &mut io) {
        Exit::Code(0) => prs_from(&String::from_utf8_lossy(&out)),
        Exit::Code(_) | Exit::Fallback => Vec::new(),
    }
}

/// What a claim's facts are read from.
#[derive(Clone, Copy)]
struct Sources<'a> {
    env: &'a Env,
    server: &'a dyn Server,
    forge: Forge,
    git: &'a dyn AheadGit,
}

fn claim_fact(
    sources: Sources<'_>,
    ws: &str,
    (repo, branch, pr): (&str, &str, Option<u64>),
    (hold_hours, now_ms): (i64, u64),
) -> ClaimFact {
    let Sources {
        env,
        server,
        forge,
        git,
    } = sources;
    let wt = env.root.join(ws).join(repo);
    let base = crate::ahead::default_branch(env, git, repo).map(|name| format!("origin/{name}"));
    let on_default = base
        .as_deref()
        .is_some_and(|name| name == format!("origin/{branch}"));
    let mut numbers: BTreeSet<u64> = pr.into_iter().collect();

    if let Some(stacks) = read_stacks(&env.root.join(".bare").join(format!("{repo}.git"))) {
        numbers.extend(
            containing(&stacks, branch)
                .into_iter()
                .flat_map(|stack| stack.layers.iter().filter_map(|layer| layer.pr)),
        );
    }
    let ahead = base
        .as_ref()
        .map_or(0, |name| count(git, &wt, &format!("{name}..HEAD")));
    let unpushed = git
        .out(&wt, &["rev-list", "--count", "@{u}..HEAD"])
        .and_then(|text| text.parse().ok())
        .unwrap_or(ahead);
    let pushed_at = git.out(&wt, &["log", "-1", "--format=%cI"]);
    let held = ob_watch::draft_hold_of(true, pushed_at.as_deref(), now_ms, hold_hours);

    ClaimFact {
        repo: repo.to_owned(),
        branch: if git.head(&wt).starts_with("detached") {
            String::new()
        } else {
            branch.to_owned()
        },
        on_default,
        dirty: git.dirty(&wt),
        ahead,
        unpushed,
        draft_held: held == ob_watch::DraftHold::Held,
        prs: pr_facts(env, (server, forge), &wt, &numbers, now_ms),
    }
}

fn facts(
    env: &Env,
    (server, forge): (&dyn Server, Forge),
    git: &dyn AheadGit,
    hold_hours: i64,
    now_ms: u64,
) -> Result<Vec<WsFact>, String> {
    let damaged = |why: StateError| why.to_string();
    let state = crate::state::load(&env.meta())
        .map_err(damaged)?
        .ok_or_else(|| "the state file could not be read".to_owned())?;
    let sources = Sources {
        env,
        server,
        forge,
        git,
    };
    let mut records = crate::state::records(&state).map_err(damaged)?;

    records.sort_by(|left, right| natural::compare(left.name(), right.name()));

    records
        .into_iter()
        .map(|record| {
            let name = record.name();
            let claims = record
                .claims()
                .map_err(damaged)?
                .into_iter()
                .map(|claim| {
                    let branch = claim.branch().map_err(damaged)?;

                    Ok(claim_fact(
                        sources,
                        name,
                        (
                            claim.repo(),
                            branch.unwrap_or_default(),
                            claim.pr().map_err(damaged)?,
                        ),
                        (hold_hours, now_ms),
                    ))
                })
                .collect::<Result<_, String>>()?;

            Ok(WsFact {
                name: name.to_owned(),
                agent: record
                    .text("agent")
                    .filter(|agent| !agent.is_empty())
                    .unwrap_or("claude")
                    .to_owned(),
                held: held_of(&env.meta(), record),
                proposals: open_proposals(env, name),
                claims,
            })
        })
        .collect()
}

/// Run `whip plan` with its arguments after the two command words.
pub(crate) fn run(
    env: &Env,
    (server, forge): (&dyn Server, Forge),
    args: &[&str],
    io: &mut Io<'_>,
) -> Exit {
    let mut json_out = false;
    let mut hold = DEFAULT_HOLD_HOURS;
    let mut words = args.iter();

    while let Some(word) = words.next() {
        match *word {
            "--json" => json_out = true,
            "--draft-hold-hours" => match words.next().and_then(|hours| hours.parse().ok()) {
                Some(hours) => hold = hours,
                None => return usage(io),
            },
            _ => return usage(io),
        }
    }
    let rows = match facts(env, (server, forge), &GitProc, hold, io.now_ms) {
        Ok(rows) => rows,
        Err(why) => {
            drop(writeln!(io.err, "overbridge: whip plan: {why}"));

            return Exit::Code(1);
        }
    };

    match io.out.write_all(render(&rows, json_out).as_bytes()) {
        Ok(()) => Exit::Code(0),
        Err(_) => Exit::Code(1),
    }
}

fn usage(io: &mut Io<'_>) -> Exit {
    drop(writeln!(io.err, "overbridge: {USAGE}"));

    Exit::Code(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn pr(number: u64) -> PrFact {
        PrFact {
            number,
            state: "OPEN".to_owned(),
            mergeable: "MERGEABLE".to_owned(),
            merge_state: "CLEAN".to_owned(),
            checks: "SUCCESS".to_owned(),
            ..PrFact::default()
        }
    }

    fn ws(claim: ClaimFact) -> WsFact {
        WsFact {
            name: "w1".to_owned(),
            agent: "claude".to_owned(),
            claims: vec![ClaimFact {
                repo: "app".to_owned(),
                branch: "feat/x".to_owned(),
                ..claim
            }],
            ..WsFact::default()
        }
    }

    fn verdict(claim: ClaimFact) -> (bool, String, Vec<String>) {
        let found = judge(&ws(claim));

        (found.send, found.reason, found.lines)
    }

    #[test]
    fn a_mergeable_pr_is_skipped_awaiting_merge() {
        assert_eq!(
            verdict(ClaimFact {
                prs: vec![pr(7)],
                ..ClaimFact::default()
            }),
            (false, "mergeable, awaiting merge".to_owned(), vec![])
        );
    }

    #[test]
    fn findings_come_in_the_skills_order() {
        let red = PrFact {
            draft: true,
            mergeable: "CONFLICTING".to_owned(),
            checks: "FAILURE".to_owned(),
            unresolved: 2,
            ..pr(7)
        };

        assert_eq!(
            verdict(ClaimFact {
                prs: vec![red],
                dirty: true,
                ..ClaimFact::default()
            }),
            (
                true,
                String::new(),
                vec![
                    "PR #7 is still a draft".to_owned(),
                    "PR #7 conflicts with the default branch".to_owned(),
                    "PR #7 has review feedback newer than the last push".to_owned(),
                    "PR #7 has a red build".to_owned(),
                    "uncommitted changes in app".to_owned(),
                ]
            )
        );
    }

    #[test]
    fn a_held_draft_drops_conflict_and_red_lines_and_is_skipped_alone() {
        let draft = PrFact {
            draft: true,
            mergeable: "CONFLICTING".to_owned(),
            checks: "FAILURE".to_owned(),
            ..pr(7)
        };

        assert_eq!(
            verdict(ClaimFact {
                prs: vec![draft.clone()],
                draft_held: true,
                ..ClaimFact::default()
            }),
            (false, "held draft".to_owned(), vec![])
        );
        assert_eq!(
            verdict(ClaimFact {
                prs: vec![draft],
                draft_held: true,
                dirty: true,
                ..ClaimFact::default()
            }),
            (
                true,
                "held draft".to_owned(),
                vec!["uncommitted changes in app".to_owned()]
            )
        );
    }

    #[test]
    fn pending_states_are_skipped_not_called_mergeable() {
        for (change, want) in [
            (
                PrFact {
                    checks: "PENDING".to_owned(),
                    ..pr(7)
                },
                "CI running",
            ),
            (
                PrFact {
                    merge_state: "BLOCKED".to_owned(),
                    ..pr(7)
                },
                "pending (blocked)",
            ),
            (
                PrFact {
                    mergeable: "UNKNOWN".to_owned(),
                    ..pr(7)
                },
                "pending (UNKNOWN)",
            ),
        ] {
            assert_eq!(
                verdict(ClaimFact {
                    prs: vec![change],
                    ..ClaimFact::default()
                })
                .1,
                want
            );
        }
    }

    #[test]
    fn branch_states_without_an_open_pr() {
        let merged = PrFact {
            state: "MERGED".to_owned(),
            ..pr(7)
        };

        for (claim, want) in [
            (
                ClaimFact {
                    prs: vec![merged],
                    ..ClaimFact::default()
                },
                (false, "merged", vec![]),
            ),
            (
                ClaimFact {
                    on_default: true,
                    ..ClaimFact::default()
                },
                (false, "on main, no changes", vec![]),
            ),
            (
                ClaimFact {
                    ahead: 2,
                    ..ClaimFact::default()
                },
                (true, "", vec!["commits on feat/x with no PR"]),
            ),
            (
                ClaimFact::default(),
                (true, "", vec!["item not yet shipped on feat/x"]),
            ),
        ] {
            let (send, reason, lines) = verdict(claim);

            assert_eq!(
                (send, reason.as_str(), lines),
                (
                    want.0,
                    want.1,
                    want.2.into_iter().map(str::to_owned).collect()
                )
            );
        }
    }

    #[test]
    fn open_proposals_are_never_skipped() {
        let mut waiting = ws(ClaimFact {
            prs: vec![pr(7)],
            ..ClaimFact::default()
        });

        waiting.proposals = 2;

        assert_eq!(judge(&waiting).lines.len(), 1);
        assert!(judge(&waiting).send);
    }

    #[test]
    fn pr_state_rows_become_facts_and_error_rows_are_left_out() {
        let answer = r#"[{"number":7,"state":"OPEN","isDraft":true,"mergeable":"MERGEABLE","mergeStateStatus":"CLEAN","reviewDecision":"CHANGES_REQUESTED","checks":"PENDING","unresolved":3},{"number":8,"error":"not found"}]"#;

        assert_eq!(
            prs_from(answer),
            vec![PrFact {
                number: 7,
                state: "OPEN".to_owned(),
                draft: true,
                mergeable: "MERGEABLE".to_owned(),
                merge_state: "CLEAN".to_owned(),
                review: "CHANGES_REQUESTED".to_owned(),
                checks: "PENDING".to_owned(),
                unresolved: 3,
            }]
        );
    }

    #[test]
    fn json_rows_carry_the_verdict_and_the_prs() {
        let rendered = render(
            &[ws(ClaimFact {
                prs: vec![pr(7)],
                ..ClaimFact::default()
            })],
            true,
        );
        let rows: Value = serde_json::from_str(&rendered).unwrap_or_default();

        assert_eq!(
            rows,
            json!([{"ws": "w1", "agent": "claude", "send": false, "reason": "mergeable, awaiting merge", "lines": [], "proposals": 0, "prs": [7]}])
        );
    }
}
