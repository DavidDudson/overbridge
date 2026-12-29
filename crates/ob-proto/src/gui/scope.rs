//! Which part of a branch a diff shows.

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Scope {
    /// The merge base with the default branch against the worktree; `HEAD` when there is none.
    Branch,
    /// `HEAD` against the worktree.
    #[default]
    Uncommitted,
    /// The merge base against `HEAD`, commits alone; empty when there is no merge base.
    Committed,
    /// Its trees come from the turn record, so it is read with the trees of that record.
    Turn,
    /// Between two commits of one repo, which the read names.
    Commits,
}

impl Scope {
    const ALL: [Self; 5] = [
        Self::Branch,
        Self::Uncommitted,
        Self::Committed,
        Self::Turn,
        Self::Commits,
    ];

    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Branch => "branch",
            Self::Uncommitted => "uncommitted",
            Self::Committed => "committed",
            Self::Turn => "turn",
            Self::Commits => "commits",
        }
    }

    #[must_use]
    pub fn from_word(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|scope| scope.word() == word)
    }

    /// Only a diff that starts at `HEAD` patches the index or the worktree.
    #[must_use]
    pub const fn patchable(self) -> bool {
        matches!(self, Self::Uncommitted)
    }
}
