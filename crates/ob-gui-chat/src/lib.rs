//! Nothing here draws or reads a socket: a source maps what it reads onto [`ChatEvent`]s (`ob-chat`). The shell hands in finished tool calls, draws the [`ob_gui_views::ViewLine`]s and opens the diff pane at a [`HunkTarget`]. An `Edit`, `Write` or `MultiEdit` card's patch is rebuilt from the response's `structuredPatch`.

mod builtins;
mod cards;
mod cards_pane;
mod composer;
mod form;
mod group;
mod markdown;
mod output;
mod pane;
mod prompts;
mod prompts_pane;
mod render;
mod repl;
mod transcript;
mod turns;

pub use builtins::{CONTROLS, Completion, ELSEWHERE, completions, terminal_only};
pub use cards::{Card, Edit, State, ToolCall, card, card_lines};
pub use cards_pane::{CardsPane, HunkTarget};
pub use composer::{Composer, ComposerView, Intent};
pub use form::{Form, LEFT_TO_CLAUDE};
pub use group::{Group, Kind, group, rows};
pub use ob_chat::{ChatEvent, ChatSection, SessionState, SlashCommand};
pub use output::{errors_from, is_error, last_command, tool};
pub use pane::ChatPane;
pub use prompts::{Answer, Choice, Pending, Prompt, Question, Reply};
pub use prompts_pane::PromptPane;
pub use render::{Options, block_lines};
pub use repl::{Summary, first_error, own_error, summary};
pub use transcript::{Block, Tool, Transcript};
pub use turns::{EditAt, Sum, edit_at, stays_when_folded, sum, turns};
