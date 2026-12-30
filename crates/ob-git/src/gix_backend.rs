//! In-process reads through gix. Every method returns `None` when gix cannot tell, and the caller then asks the CLI.

use std::path::Path;

use gix::ObjectId;

#[derive(Debug, Clone, Copy, Default)]
pub struct GixGit;

fn open(wt: &Path) -> Option<gix::Repository> {
    let repo = gix::open(wt).ok()?;

    repo.config_snapshot()
        .string("extensions.refStorage")
        .is_none_or(|format| &format[..] == b"files")
        .then_some(repo)
}

/// Uses the commit-graph file when there is one.
fn walk(
    repo: &gix::Repository,
    head: ObjectId,
    hidden: Vec<ObjectId>,
) -> Option<gix::revision::Walk<'_>> {
    let graph = repo.commit_graph_if_enabled().ok().flatten();

    repo.rev_walk([head])
        .with_commit_graph(graph)
        .with_hidden(hidden)
        .all()
        .ok()
}

impl GixGit {
    #[must_use]
    pub fn current_branch(&self, wt: &Path) -> Option<Option<String>> {
        let repo = open(wt)?;
        let name = repo.head_name().ok()?;

        Some(name.map(|short| short.shorten().to_string()))
    }

    #[must_use]
    pub fn head_sha(&self, wt: &Path) -> Option<String> {
        open(wt)?.head_id().ok().map(|id| id.to_string())
    }

    #[must_use]
    pub fn short_head(&self, wt: &Path) -> Option<String> {
        let repo = open(wt)?;
        let id = repo.head_id().ok()?;

        Some(id.shorten_or_id().to_string())
    }

    /// `origin`'s fetch URL, `url.*.insteadOf` rewrites applied.
    #[must_use]
    pub fn remote_url(&self, wt: &Path) -> Option<String> {
        let repo = open(wt)?;
        let remote = repo.find_remote("origin").ok()?;

        Some(
            remote
                .url(gix::remote::Direction::Fetch)?
                .to_bstring()
                .to_string(),
        )
    }

    #[must_use]
    pub fn head_time_ms(&self, wt: &Path) -> Option<i64> {
        let repo = open(wt)?;
        let commit = repo.head_commit().ok()?;

        commit.time().ok()?.seconds.checked_mul(1000)
    }

    #[must_use]
    pub fn contained_in_pr_head(&self, wt: &Path, pr_head: &str) -> Option<bool> {
        let repo = open(wt)?;
        let target = repo.rev_parse_single(pr_head).ok()?.detach();
        let head = repo.head_id().ok()?.detach();

        Some(repo.merge_base(head, target).ok()??.detach() == head)
    }

    #[must_use]
    pub fn has_stash(&self, wt: &Path, names: &[&str]) -> Option<bool> {
        let repo = open(wt)?;
        let Some(stash) = repo.try_find_reference("refs/stash").ok()? else {
            return Some(false);
        };
        let mut platform = stash.log_iter();
        let lines = platform.all().ok()??;
        let mut messages = String::new();

        for line in lines {
            messages.push_str(&line.ok()?.message.to_string());
            messages.push('\n');
        }

        Some(crate::cli::stash_mentions(&messages, names))
    }

    #[must_use]
    pub fn has_unpushed(&self, wt: &Path) -> Option<bool> {
        let repo = open(wt)?;
        let head = repo.head_id().ok()?.detach();
        let mut tips: Vec<ObjectId> = Vec::new();

        for reference in repo.references().ok()?.prefixed("refs/remotes/").ok()? {
            tips.push(reference.ok()?.peel_to_id().ok()?.detach());
        }
        let mut walk = walk(&repo, head, tips)?;

        match walk.next() {
            None => Some(false),
            Some(Ok(_)) => Some(true),
            Some(Err(_)) => None,
        }
    }

    #[must_use]
    pub fn commits_past(&self, wt: &Path, reference: &str) -> Option<u32> {
        let repo = open(wt)?;
        let hidden = repo.rev_parse_single(reference).ok()?.detach();
        let head = repo.head_id().ok()?.detach();
        let mut count: u32 = 0;

        for info in walk(&repo, head, vec![hidden])? {
            info.ok()?;
            count = count.checked_add(1)?;
        }

        Some(count)
    }

    #[must_use]
    pub fn merge_base(&self, wt: &Path, left: &str, right: &str) -> Option<String> {
        let repo = open(wt)?;
        let left = repo.rev_parse_single(left).ok()?.detach();
        let right = repo.rev_parse_single(right).ok()?.detach();

        Some(repo.merge_base(left, right).ok()??.to_string())
    }
}
