//! Keeps private information out of writes to public repos: one pure matcher ([`matcher`]), the terms it looks for
//! ([`terms`]), who can read the target ([`visibility`]) and the gate every write path calls ([`gate`]).

pub mod config;
pub mod gate;
pub mod gh_args;
pub mod matcher;
pub mod push;
pub mod terms;
pub mod visibility;

pub use config::PrivateSection;
pub use gate::{Gate, Refusal};
pub use matcher::{Finding, Terms};
pub use visibility::Visibility;
