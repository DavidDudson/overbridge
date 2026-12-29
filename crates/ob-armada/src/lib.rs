//! An armada is a list of work items with dependencies, started workspace by workspace as each is unblocked.
//!
//! `model` is what is saved, `check` refuses a list that can never finish, `observe` moves items on from what GitHub
//! says, `plan` decides what to do next, `focus` holds it to one chain, `retry` handles a failed start and `block` puts an item back in the queue, `follow` adds a ticket filed from a member. All of it is pure.

mod block;
mod check;
mod config;
mod focus;
mod follow;
mod model;
mod observe;
mod plan;
mod queue;
mod retry;
#[cfg(test)]
mod testing;

pub use block::{BlockRefusal, block};
pub use check::{Fault, check};
pub use config::ArmadaSection;
pub use focus::{chain, stuck as focus_stuck};
pub use follow::{follow, works_in};
pub use model::{Armada, Base, Item, Linked, Mode, Shelf, Stacking, Status};
pub use observe::{Fact, PrState, observe};
pub use plan::{Action, Limits, plan, standing};
pub use queue::{LOOP, MOST_AT_ONCE, keep_started, refill};
pub use retry::{Stuck, start_failed, stuck};
