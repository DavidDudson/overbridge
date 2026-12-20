//! The terminal sidebar's host: `ob-sidebar` on a terminal through `ob-pane`.

mod actions;
mod app;
mod bindings;
mod cards;
mod config;
mod decorators;
mod errors;
mod extras;
mod facts;
mod history;
mod judge;
mod listing;
mod queue;
mod reap_marks;
mod runner;
mod source;
mod tabs;
mod views;

pub use actions::{MuxActions, Site};
pub use bindings::{Facts, MuxBindings};
pub use app::{App, Look, Looks, Poll, Settled, World};
pub use cards::{CardFeed, Change, cards_from, view_reader};
pub use config::RootConfig;
pub use decorators::{Decorators, Spec as DecoratorSpec, Wiring as DecoratorWiring, input_key};
pub use errors::ErrorHint;
pub use extras::{Around, RootExtras};
pub use facts::{Claim, GitFacts, Probe};
pub use history::{History, Travelled, move_with_history, read_history, travel, visit};
pub use judge::{Reads as JudgeReads, RootJudge};
pub use listing::{Inputs as ListingInputs, Listing};
pub use queue::QueueRead;
pub use reap_marks::read_reap_marks;
pub use runner::{ChildRunner, Ends, child_error};
pub use tabs::MuxTabs;
pub use source::{Reach as SourceReach, StateSource};
pub use views::{Offered, Reach, Views};
