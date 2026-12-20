//! How a list is ordered (`src/sort-mode.ts`): every mode ends in the name, so the order never changes between two draws.

/// The orderings a list cycles through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortMode {
    Alpha,
    /// What needs doing first.
    #[default]
    Status,
    Age,
}

impl SortMode {
    /// What the mode is called on screen.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Alpha => "a-z",
            Self::Status => "by status",
            Self::Age => "by age",
        }
    }

    /// The mode after this one, wrapping.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Alpha => Self::Status,
            Self::Status => Self::Age,
            Self::Age => Self::Alpha,
        }
    }
}
