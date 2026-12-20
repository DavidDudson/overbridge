//! What decides whether a stopped workspace finished (`factsOf` and `claimsAhead` of `src/finish.ts`, `noUnsavedWork` of `src/top.ts`).

use std::path::{Path, PathBuf};

use ob_git::GitRead;
use ob_sidebar::{FinishFacts, top_cache_fault};
use serde_json::{Map, Value};

/// The git reads a finish check makes.
pub trait Probe {
    fn is_dirty(&self, tree: &Path) -> bool;
    fn has_stash(&self, tree: &Path, branch: Option<&str>) -> bool;
    fn has_unpushed(&self, tree: &Path) -> bool;
    fn contained_in_pr_head(&self, tree: &Path, head: &str) -> bool;
    fn commits_past(&self, tree: &Path, reference: &str) -> Option<u32>;
}

impl<G: GitRead> Probe for G {
    fn is_dirty(&self, tree: &Path) -> bool {
        GitRead::is_dirty(self, tree)
    }

    fn has_stash(&self, tree: &Path, branch: Option<&str>) -> bool {
        GitRead::has_stash(self, tree, &[branch])
    }

    fn has_unpushed(&self, tree: &Path) -> bool {
        GitRead::has_unpushed(self, tree)
    }

    fn contained_in_pr_head(&self, tree: &Path, head: &str) -> bool {
        GitRead::contained_in_pr_head(self, tree, head)
    }

    fn commits_past(&self, tree: &Path, reference: &str) -> Option<u32> {
        GitRead::commits_past(self, tree, reference)
    }
}

/// One repo a workspace claims.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    pub repo: String,
    pub branch: Option<String>,
}

/// The claims of a workspace; none when the state has no such workspace.
type Claims<'a> = dyn Fn(&str) -> Option<Vec<Claim>> + 'a;
/// A repo's default branch.
type Base<'a> = dyn Fn(&str) -> Option<String> + 'a;

/// Reads the facts of one workspace from its worktrees, its top cache and its proposals.
pub struct GitFacts<'a, P: Probe> {
    probe: P,
    meta: PathBuf,
    root: PathBuf,
    claims: Box<Claims<'a>>,
    base: Box<Base<'a>>,
}

impl<P: Probe> std::fmt::Debug for GitFacts<'_, P> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("GitFacts").finish_non_exhaustive()
    }
}

/// The parts of the top cache a finish check reads, once the claims are known to still match it.
struct Landing {
    open: bool,
    merged: Option<Map<String, Value>>,
}

impl<'a, P: Probe> GitFacts<'a, P> {
    #[must_use]
    pub fn new(
        probe: P,
        meta: PathBuf,
        root: PathBuf,
        claims: Box<Claims<'a>>,
        base: Box<Base<'a>>,
    ) -> Self {
        Self {
            probe,
            meta,
            root,
            claims,
            base,
        }
    }

    /// The facts of `ws`; none when its claims cannot be read.
    #[must_use]
    pub fn facts(&self, ws: &str) -> Option<FinishFacts> {
        let claims = (self.claims)(ws)?;
        let landing = self.landing(ws, &claims);
        let landed = landing.open || landing.merged.is_some();
        let clean = landing.merged.as_ref().map_or_else(
            || self.pushed(ws, &claims),
            |heads| self.merged_clean(ws, &claims, heads),
        );
        let ahead = !landed && self.ahead(ws, &claims);

        Some(FinishFacts {
            clean,
            landed,
            ahead,
            open_proposals: self.open_proposals(ws),
        })
    }

    fn tree(&self, ws: &str, repo: &str) -> PathBuf {
        self.root.join(ws).join(repo)
    }

    /// `claimedCache`: a merged or open PR counts only while every claim is still on the branch the cache was built for.
    fn landing(&self, ws: &str, claims: &[Claim]) -> Landing {
        let none = Landing {
            open: false,
            merged: None,
        };
        let Some(raw) = std::fs::read_to_string(self.meta.join("top").join(format!("{ws}.json")))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        else {
            return none;
        };

        if top_cache_fault(&raw).is_some() {
            return none;
        }

        let open = raw.get("prsOpen").and_then(Value::as_bool) == Some(true);
        let merged = raw.get("merged").and_then(Value::as_object).cloned();

        if !open && merged.is_none() {
            return none;
        }

        let branches = raw.get("branches").and_then(Value::as_object);
        let moved = claims.iter().any(|claim| {
            claim.branch.as_deref().is_some_and(|branch| {
                branches
                    .and_then(|known| known.get(&claim.repo))
                    .and_then(Value::as_str)
                    != Some(branch)
            })
        });

        if moved {
            none
        } else {
            Landing { open, merged }
        }
    }

    /// `gitClean`: nothing uncommitted, unpushed or stashed.
    fn pushed(&self, ws: &str, claims: &[Claim]) -> bool {
        claims.iter().all(|claim| {
            let tree = self.tree(ws, &claim.repo);

            !self.probe.is_dirty(&tree)
                && !self.probe.has_unpushed(&tree)
                && !self.probe.has_stash(&tree, claim.branch.as_deref())
        })
    }

    /// `mergedClean`: nothing uncommitted or stashed, and each merged repo's HEAD is in its PR's head commit.
    fn merged_clean(&self, ws: &str, claims: &[Claim], heads: &Map<String, Value>) -> bool {
        claims.iter().all(|claim| {
            let tree = self.tree(ws, &claim.repo);

            if !tree.exists() {
                return true;
            }

            if self.probe.is_dirty(&tree) || self.probe.has_stash(&tree, claim.branch.as_deref()) {
                return false;
            }

            heads.get(&claim.repo).and_then(Value::as_str).map_or_else(
                || !self.probe.has_unpushed(&tree),
                |head| self.probe.contained_in_pr_head(&tree, head),
            )
        })
    }

    /// `claimsAhead`: a claimed branch holds commits past its default branch; one git cannot read counts as ahead.
    fn ahead(&self, ws: &str, claims: &[Claim]) -> bool {
        claims.iter().any(|claim| {
            let tree = self.tree(ws, &claim.repo);

            if claim.branch.is_none() || !tree.exists() {
                return false;
            }

            let Some(base) = (self.base)(&claim.repo) else {
                return true;
            };

            self.probe
                .commits_past(&tree, &format!("origin/{base}"))
                .is_none_or(|past| past > 0)
        })
    }

    /// The stored proposals still `pending` or `changed`.
    fn open_proposals(&self, ws: &str) -> u32 {
        let Some(raw) =
            std::fs::read_to_string(self.meta.join("propose").join(format!("{ws}.json")))
                .ok()
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        else {
            return 0;
        };

        if raw.get("v").and_then(Value::as_f64) != Some(1.0) {
            return 0;
        }

        let open = raw
            .get("proposals")
            .and_then(Value::as_array)
            .map_or(0, |list| {
                list.iter()
                    .filter(|item| {
                        matches!(
                            item.get("status").and_then(Value::as_str),
                            Some("pending" | "changed")
                        )
                    })
                    .count()
            });

        u32::try_from(open).unwrap_or(u32::MAX)
    }
}
