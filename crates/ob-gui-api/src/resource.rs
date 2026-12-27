use crate::Token;

/// A machine resource the window names; each keeps one icon and one colour wherever it is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resource {
    Cpu,
    Gpu,
    Memory,
}

impl Resource {
    #[must_use]
    pub const fn token(self) -> Token {
        match self {
            Self::Cpu => Token::ResourceCpu,
            Self::Gpu => Token::ResourceGpu,
            Self::Memory => Token::ResourceMemory,
        }
    }
}
