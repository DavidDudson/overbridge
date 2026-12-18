//! The typed errors of `ob-mcp`. Their text is what the tool server shows the model and the operator.

/// Why the tool table does not load.
#[derive(Debug, thiserror::Error)]
pub enum TableError {
    /// The text is not a valid table.
    #[error("tool table: {0}")]
    Parse(#[source] serde_json::Error),
    /// A hint pattern does not compile.
    #[error("tool table: hint pattern {pattern}: {source}")]
    Hint {
        /// The pattern source.
        pattern: String,
        /// Why it does not compile.
        #[source]
        source: regress::Error,
    },
}

/// Why a tool call's arguments do not become a command line. `eg` is a working call, appended to every text.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ArgsError {
    /// The call names an argument the tool does not take.
    #[error("unknown argument '{name}': {takes}.{eg}")]
    Unknown {
        /// The argument.
        name: String,
        /// What the tool takes.
        takes: String,
        /// A working call.
        eg: String,
    },
    /// An argument has the wrong shape.
    #[error("{name} must be {expected}, got {got}.{eg}")]
    Shape {
        /// The argument.
        name: String,
        /// The shape it needs.
        expected: String,
        /// What was received.
        got: String,
        /// A working call.
        eg: String,
    },
    /// A required positional is absent or empty.
    #[error("missing {name} ({description}).{eg}")]
    Missing {
        /// The positional.
        name: String,
        /// What it is for.
        description: String,
        /// A working call.
        eg: String,
    },
    /// A positional would read as a flag.
    #[error("{name} must not start with -, got {got}.{eg}")]
    LeadingDash {
        /// The positional.
        name: String,
        /// What was received.
        got: String,
        /// A working call.
        eg: String,
    },
}

/// Why the stdio tool server stopped.
#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    /// The embedded tool table does not load.
    #[error(transparent)]
    Table(#[from] TableError),
    /// The marker that tells the hook a server is up could not be written.
    #[error("cannot write the tool-server marker: {0}")]
    Marker(#[source] std::io::Error),
    /// Reading stdin or writing stdout failed.
    #[error("stdio: {0}")]
    Stdio(#[source] std::io::Error),
}
