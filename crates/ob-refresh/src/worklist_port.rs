//! The work list port: what each tracker's provider crate plans and reads.

use serde_json::Value;

use crate::worklist_board::{Columns, Ctx, Fail, Project, Scope};

/// A repo's `project-management` block, as the resolved config holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectBlock {
    pub name: String,
    pub project: String,
    pub url: Option<String>,
    pub jql: Option<String>,
    pub scope: Option<Scope>,
    pub worklist_project: Option<String>,
    pub statuses: Option<Vec<String>>,
    /// Whether its issues and PRs may be joined into tickets.
    pub join: bool,
}

/// What the plan reads of one repo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoBoard {
    pub repo: String,
    pub url: String,
    pub pm: Option<ProjectBlock>,
    pub columns: Columns,
}

/// One board read.
#[derive(Clone, PartialEq, Eq)]
pub enum Source {
    /// The board of one forge repo.
    Repo {
        provider: &'static WorkListProvider,
        repo: String,
        slug: String,
        columns: Columns,
        scope: Option<Scope>,
        project: Option<Project>,
        /// Whether to list its PRs, as a ticket system's rows may claim them.
        list_pulls: bool,
        join: bool,
    },
    /// A ticket project over several repos.
    Tickets {
        provider: &'static WorkListProvider,
        project: String,
        repos: Vec<String>,
        filter: Option<String>,
        site: Option<String>,
        /// Set by a caller's choice; `worklist-scope` does not shape a ticket read.
        scope: Option<Scope>,
        /// The forge repos whose PRs may name its tickets: (repo, `owner/name`).
        slugs: Vec<(String, String)>,
    },
}

impl Source {
    /// The repo or project the note of a failed read starts with.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Repo { repo, .. } => repo,
            Self::Tickets { project, .. } => project,
        }
    }

    #[must_use]
    pub const fn provider(&self) -> &'static WorkListProvider {
        match self {
            Self::Repo { provider, .. } | Self::Tickets { provider, .. } => provider,
        }
    }
}

/// [`crate::worklist_refresh::Board::key`] digests this text: keep its names and field order.
impl std::fmt::Debug for Source {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut text = out.debug_struct(self.provider().label);

        match self {
            Self::Repo {
                repo,
                slug,
                columns,
                scope,
                project,
                list_pulls,
                join,
                ..
            } => text
                .field("repo", repo)
                .field("slug", slug)
                .field("columns", columns)
                .field("scope", scope)
                .field("project", project)
                .field("list_pulls", list_pulls)
                .field("join", join),
            Self::Tickets {
                project,
                repos,
                filter,
                site,
                scope,
                slugs,
                ..
            } => text
                .field("project", project)
                .field("repos", repos)
                .field("filter", filter)
                .field("site", site)
                .field("scope", scope)
                .field("slugs", slugs),
        }
        .finish()
    }
}

/// A provider's reads, and a note for each repo it could not plan.
#[derive(Debug, Default)]
pub struct Planned {
    pub sources: Vec<Source>,
    /// Repos with no read.
    pub cannot: Vec<String>,
    /// Repos read without a setting that is no good.
    pub bad: Vec<String>,
}

/// The rows of one source, with what reading them found out.
#[derive(Debug, Default)]
pub struct Listed {
    pub rows: Vec<Value>,
    /// Why the rows' facts were not read.
    pub unread: Option<String>,
    /// Why the items blocked outside the list were not counted.
    pub uncounted: Option<String>,
    pub waits: Vec<Value>,
    pub limits: Vec<String>,
    pub reread: Vec<String>,
}

/// Plans the reads of the repos whose block names a provider.
pub type Plan =
    fn(&'static WorkListProvider, &[(&RepoBoard, &ProjectBlock)]) -> Result<Planned, Fail>;

/// One tracker's work list.
#[derive(Clone, Copy)]
pub struct WorkListProvider {
    /// The `project-management.name` it serves.
    pub name: &'static str,
    /// The program its reads run.
    pub program: &'static str,
    /// The part of a read's cache key that names it.
    pub key: &'static str,
    /// The variant name the cache key's digest holds.
    pub label: &'static str,
    /// The reads of the repos whose block names it.
    pub plan: Plan,
    /// The rows of a source it planned; `facts` is false while the forge is paused.
    pub read: fn(&Ctx<'_>, &Source, bool) -> Result<Listed, Fail>,
    /// How the ticket reader reads one of its ids.
    pub reader: ob_tickets::ReadProvider,
}

impl std::fmt::Debug for WorkListProvider {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("WorkListProvider")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl PartialEq for WorkListProvider {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

impl Eq for WorkListProvider {}

/// The linked trackers' work lists, in the order their reads are made.
pub type WorkListProviders = &'static [WorkListProvider];
