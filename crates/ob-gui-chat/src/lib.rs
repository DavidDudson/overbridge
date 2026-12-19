//! The chat pane of the GUI, free of any toolkit.
//!
//! The chat is off by default (the Claude pane is the real `claude` TUI in a terminal until the cutover shows a
//! need for structured chat, #590). This crate holds what a structured chat needs and nothing that draws: the
//! [`ChatEvent`]s a chat source sends, the [`Transcript`] they build, the markdown renderer, the [`ChatPane`] that
//! scrolls and selects, and the [`Composer`] the user writes in.
//!
//! The event shape is this crate's own minimal protocol: the decision records of the chat spikes had not landed
//! when it was written, so a source maps what it reads onto these events and nothing else depends on its format.

mod composer;
mod config;
mod event;
mod markdown;
mod pane;
mod render;
mod transcript;

pub use composer::{Composer, ComposerView, Intent};
pub use config::ChatSection;
pub use event::ChatEvent;
pub use pane::ChatPane;
pub use render::{Options, block_lines};
pub use transcript::{Block, Tool, Transcript};
