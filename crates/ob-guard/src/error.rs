//! The typed errors of `ob-guard`.

use ob_config::ConfigError;

/// Why the guard could not read its config. The caller blocks: the guard fails closed.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    /// The root config is unreadable or invalid.
    #[error(transparent)]
    Config(#[from] ConfigError),
    /// The root config parsed but holds no guard block.
    #[error("the root config has no readable guard block")]
    NoGuardBlock,
}

/// Why `rm_allow::verdict` still sends a removal to the permission prompt.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RmRefusal {
    /// The state file has no such workspace.
    #[error("no workspace named {0}")]
    NoWorkspace(String),
    /// An admin workspace is the user's to remove.
    #[error("an admin workspace is removed by the user")]
    Admin,
    /// A review environment is the user's to remove.
    #[error("a review environment is removed by the user")]
    Review,
    /// Removal is already under way.
    #[error("it is already being removed")]
    Removing,
    /// The cleanup mark is missing or a commit, push or PR cleared it.
    #[error("it is not marked ready for cleanup, or a commit, push or PR since cleared the mark")]
    NotMarked,
    /// Uncommitted or unpushed work, one repo name per entry.
    #[error("it has unsaved work in {0}")]
    Unsaved(String),
    /// Proposals still wait on the user.
    #[error("{count} proposal{} still wait on the user", plural(*.count))]
    Proposals {
        /// How many are open.
        count: usize,
    },
}

const fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

/// Why a native `overbridge` command line does not become tool arguments.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum ArgsError {
    /// A required positional is absent.
    #[error("missing {0}")]
    Missing(String),
    /// Words are left once every positional is bound.
    #[error("extra words {0}")]
    Extra(String),
    /// A flag the tool has no argument for.
    #[error("the flag {0} has no tool argument")]
    UnknownFlag(String),
    /// A flag that takes a value was last.
    #[error("{0} needs a value")]
    NeedsValue(String),
}
