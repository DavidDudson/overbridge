//! The GUI chat's toolkit-free core: the transcript a chat source builds, tool-call cards that show an edit's patch
//! inline, and the prompts that wait for the user.
//!
//! The chat is off by default (the Claude pane is the real `claude` TUI in a terminal until the cutover shows a
//! need for structured chat, #590). Nothing here draws or reads a socket: a source sends [`ChatEvent`]s and the
//! [`Transcript`] they build is what the shell shows.
//!
//! A card is built from one finished tool call as the agent hook sees it (name, input, response); an `Edit`, `Write`
//! or `MultiEdit` card carries the call's own patch, rebuilt from the response's `structuredPatch` the way
//! `src/edit-patches.ts` records it. The shell hands the calls in, draws the [`ob_gui_views::ViewLine`]s and opens the
//! diff pane at the [`HunkTarget`] a card asks for.
//! need for structured chat, #590). This crate holds what a structured chat needs and nothing that draws: the
//! [`ChatEvent`]s a chat source sends, the [`Transcript`] they build, the markdown renderer, the [`ChatPane`] that
//! scrolls and selects, and the [`Composer`] the user writes in.
//!
//! The event shape is this crate's own minimal protocol: the decision records of the chat spikes had not landed
//! when it was written, so a source maps what it reads onto these events and nothing else depends on its format.

mod cards;
mod cards_pane;
mod composer;
mod config;
mod event;
mod markdown;
mod pane;
mod prompts;
mod prompts_pane;
mod render;
mod transcript;

pub use cards::{Card, Edit, State, ToolCall, card, card_lines};
pub use cards_pane::{CardsPane, HunkTarget};
pub use composer::{Composer, ComposerView, Intent};
pub use config::ChatSection;
pub use event::ChatEvent;
pub use pane::ChatPane;
pub use prompts::{Answer, Choice, Pending, Prompt, Question, Reply};
pub use prompts_pane::PromptPane;
pub use render::{Options, block_lines};
pub use transcript::{Block, Tool, Transcript};
