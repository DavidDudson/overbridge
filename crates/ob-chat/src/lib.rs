//! The chat events a source reports, the parser of Claude Code's transcript and the `gui-chat:` section. A source maps what it reads onto [`ChatEvent`]s, and only the source knows its format.

mod claude;
mod command;
mod config;
mod event;
mod gate;
mod live;
mod patch;
mod view;

pub use claude::claude_events;
pub use command::{ChatCommand, PermissionMode, Verdict};
pub use config::ChatSection;
pub use event::{ChatEvent, SlashCommand};
pub use gate::{gate_answer, gate_commands, gate_requests};
pub use live::{Heard, LiveStream, Permission, Refused};
pub use patch::patch_body;
pub use view::{ChatView, SessionState};
