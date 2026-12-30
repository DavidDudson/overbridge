//! Nothing here draws or reads a socket: a source maps what it reads onto [`ChatEvent`]s, and only the source knows its format. The shell hands in finished tool calls, draws the [`ob_gui_views::ViewLine`]s and opens the diff pane at a [`HunkTarget`]. An `Edit`, `Write` or `MultiEdit` card's patch is rebuilt from the response's `structuredPatch`.

mod cards;
mod cards_pane;
mod claude;
mod composer;
mod config;
mod event;
mod markdown;
mod pane;
mod prompts;
mod prompts_pane;
mod render;
mod repl;
mod transcript;

pub use cards::{Card, Edit, State, ToolCall, card, card_lines};
pub use cards_pane::{CardsPane, HunkTarget};
pub use claude::claude_events;
pub use composer::{Composer, ComposerView, Intent};
pub use config::ChatSection;
pub use event::ChatEvent;
pub use pane::ChatPane;
pub use prompts::{Answer, Choice, Pending, Prompt, Question, Reply};
pub use prompts_pane::PromptPane;
pub use render::{Options, block_lines};
pub use repl::{Summary, first_error, summary};
pub use transcript::{Block, Tool, Transcript};
