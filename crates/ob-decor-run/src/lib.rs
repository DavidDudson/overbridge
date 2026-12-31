//! What is laid over the lists a person reads: decorator runs and their badges, ticket and PR decoration, work-list
//! facts and silences. `ob` serves the commands; obd reads the decoration.

pub mod decorators;
pub mod decorators_run;
pub mod silence;

mod decor_text;
mod decorators_list;
mod held;
mod pr_decor;
mod ticket_decor;
mod worklist_facts;

pub use decorators_list::decorate_list;
pub use held::{held_list, held_lists, held_worklist};
use ob_cmd::{Exit, Io, Server};
pub use pr_decor::pr_decor;
pub use ticket_decor::{decorate_tickets, worklist_decor};
pub use worklist_facts::worklist_facts;
