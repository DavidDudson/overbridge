//! Adapters: what the rest of overbridge already records, turned into [`crate::Event`]s and folded by [`crate::step()`].
//!
//! [`derive()`] reads the live facts a view has at hand (the agent file, the check tickets, the PR cache, the watch and
//! the marks); [`replay`] reads recorded history lines. Both fold the same machine, so a card and a replay agree.

mod facts;
mod history;

pub use facts::{
    AgentFacts, CheckFacts, Derived, Facts, Marks, PhaseFacts, PrFacts, WatchFacts, derive,
};
pub use history::replay;
