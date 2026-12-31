//! The chat events a source reports, the parser of Claude Code's transcript and the `gui-chat:` section. A source maps what it reads onto [`ChatEvent`]s, and only the source knows its format.

mod claude;
mod config;
mod event;
mod patch;

pub use claude::claude_events;
pub use config::ChatSection;
pub use event::ChatEvent;
pub use patch::patch_body;
