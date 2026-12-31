use ob_argv::ArgError;
use ob_config::ConfigError;
use ob_request_policy::{CLAIM_MAX, WHY_MAX};

use crate::reply::USAGE;
use crate::store::StoreError;

#[derive(Debug, thiserror::Error)]
/// Printed as `overbridge: <message>` with exit 1.
pub(crate) enum CommandError {
    #[error(transparent)]
    Args(#[from] ArgError),
    #[error("unexpected {0} before --: put the command after --\n{USAGE}", USAGE = USAGE)]
    Stray(String),
    #[error(
        "--why is required. State what the command is for and why the agent cannot run it.\n{USAGE}",
        USAGE = USAGE
    )]
    WhyMissing,
    #[error("--why-you is required: say why the user has to run it")]
    WhyYouMissing,
    #[error("--why is longer than {WHY_MAX} characters", WHY_MAX = WHY_MAX)]
    WhyLong,
    #[error("{name} is longer than {CLAIM_MAX} characters", CLAIM_MAX = CLAIM_MAX)]
    ClaimLong { name: &'static str },
    #[error("no command given\n{USAGE}", USAGE = USAGE)]
    NoCommand,
    #[error("--{name} expects a whole number of seconds, {min} or more (got '{text}')")]
    Seconds {
        name: &'static str,
        min: i64,
        text: String,
    },
    /// `status` or `wait` with no id or more than one, or a count that is not a whole number of seconds.
    #[error("{USAGE}", USAGE = USAGE)]
    Usage,
    /// Worded as `ob config` prints it.
    #[error("{}", .0.refusal())]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Store(#[from] StoreError),
}
