//! Why `overbridge request` stopped before it had a reply: each variant words itself as the TypeScript command did.

use ob_argv::ArgError;
use ob_config::ConfigError;
use ob_request_policy::WHY_MAX;

use crate::reply::USAGE;
use crate::store::StoreError;

/// A failure printed as `overbridge: <message>` with exit 1.
#[derive(Debug, thiserror::Error)]
pub(crate) enum CommandError {
    /// A command line Node's `parseArgs` refuses.
    #[error(transparent)]
    Args(#[from] ArgError),
    #[error("unexpected {0} before --: put the command after --\n{USAGE}", USAGE = USAGE)]
    Stray(String),
    #[error(
        "--why is required: say what the command is for and why the agent cannot do it itself\n{USAGE}",
        USAGE = USAGE
    )]
    WhyMissing,
    #[error("--why is longer than {WHY_MAX} characters", WHY_MAX = WHY_MAX)]
    WhyLong,
    #[error("no command given\n{USAGE}", USAGE = USAGE)]
    NoCommand,
    #[error("--{name} expects a whole number of seconds, {min} or more (got '{text}')")]
    Seconds {
        name: &'static str,
        min: i64,
        text: String,
    },
    /// `status` or `wait` with no id, more than one, or a count that is not a whole number of seconds.
    #[error("{USAGE}", USAGE = USAGE)]
    Usage,
    /// The root config cannot be read; the words are the ones `ob config` prints.
    #[error("{}", .0.refusal())]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Store(#[from] StoreError),
}
