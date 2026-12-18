//! The data views of the GUI (top, PR triage, turns, requests, stats), free of any toolkit.
//!
//! A view reads the JSON the server already serves at `GET /view/<path>` and re-reads it when an `event: changed`
//! frame names it: [`ViewKey`] maps the one to the other, [`Fetch`] is the injected transport, and [`Slot`] keeps
//! the last model that read well. The panes (a later layer) implement `ob_gui_api::Pane` over the models; nothing
//! here names a window system or polls.

mod fetch;
mod key;
mod slot;
mod worklist;

pub use fetch::{Fetch, FetchError, LoadError, load};
pub use key::{PrKind, ViewKey};
pub use slot::{Slot, compat_notice};
pub use worklist::{
    Query, Ready, Row, Sort, epic_text, has_epic, ready_of, row_key, rows, selected_after,
};
