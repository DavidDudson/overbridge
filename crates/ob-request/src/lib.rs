//! The request store behind `overbridge request` and the permission-prompt gate: one file per request in
//! `<meta>/requests`, an audit log, and a digest over each request's identity so an approval binds to what was shown.
//! The files are the ones `src/request-store.ts` reads and writes.

mod policy;
mod record;
mod store;

pub use policy::{ARGV_ITEM_MAX, WHY_MAX, argv_problem};
pub use record::{Identity, Kind, Record, Status, argv_key, digest_of};
pub use store::{Limits, NewRequest, Refusal, Store, random_id};
