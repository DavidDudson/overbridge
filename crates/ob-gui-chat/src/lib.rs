//! The GUI chat's toolkit-free core: tool-call cards that show an edit's patch inline, and the prompts that wait for the user.
//!
//! A card is built from one finished tool call as the agent hook sees it (name, input, response); an `Edit`, `Write`
//! or `MultiEdit` card carries the call's own patch, rebuilt from the response's `structuredPatch` the way
//! `src/edit-patches.ts` records it. Nothing here reads a transcript or a socket: the shell hands the calls in,
//! draws the [`ob_gui_views::ViewLine`]s and opens the diff pane at the [`HunkTarget`] a card asks for.

mod cards;
mod cards_pane;
mod prompts;
mod prompts_pane;

pub use cards::{Card, Edit, State, ToolCall, card, card_lines};
pub use cards_pane::{CardsPane, HunkTarget};
pub use prompts::{Answer, Choice, Pending, Prompt, Question, Reply};
pub use prompts_pane::PromptPane;
