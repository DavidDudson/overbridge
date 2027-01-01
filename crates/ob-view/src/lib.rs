//! Builders are pure: a caller reads files into input types. Key order matters, so maps kept in order are [`Ordered`].

#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

pub mod apps;
pub mod apps_usage;
pub mod armada_summary;
pub mod armadas;
pub mod artifacts;
pub mod automation;
pub mod cache_shape;
mod caches;
pub mod cards;
mod change;
pub mod checkout;
pub mod components;
pub mod cost;
pub mod departures;
mod facts;
pub mod feedback;
pub mod find;
pub mod finished;
pub mod finished_diff;
pub mod finished_turns;
pub mod held;
pub mod hold;
pub mod inbox;
pub mod labels;
pub mod milestones;
mod ordered;
mod progress;
pub mod proposals;
pub mod prs;
pub mod read;
mod reading;
pub mod reaper;
pub mod releases;
pub mod repos;
pub mod requests;
pub mod restart;
pub mod review;
mod script;
pub mod settings_view;
pub mod sidebar;
mod silence;
mod state;
mod steps;
pub mod tasks;
#[cfg(test)]
mod testkit_bots;
pub mod top;
pub mod turns;
mod whole;
pub mod work_index;
pub mod worklist;

pub use change::Linked;
pub use ordered::Ordered;
pub use silence::Silence;
