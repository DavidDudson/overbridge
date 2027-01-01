use std::io;

#[derive(Debug, thiserror::Error)]
pub enum Failure {
    #[error("the spawn spec has no argv")]
    EmptyArgv,
    #[error("could not start {program}: {reason}")]
    Spawn { program: String, reason: String },
    #[error("the session has ended")]
    Ended,
    #[error("a session named {0} is already running")]
    Exists(String),
    #[error("the session is controlled by {0:?}. This client may only view")]
    Controlled(String),
    #[error("the server is closing")]
    Closing,
    #[error("no session named {0}")]
    Unknown(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}
