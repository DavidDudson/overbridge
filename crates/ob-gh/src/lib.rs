//! In-process GitHub access for the overbridge server.
//!
//! [`RateGate`] is the port of `src/rate-limit.ts`: a rate-limit reply pauses every call until GitHub's reset, and a low
//! points reading holds back everything but cache misses. [`GhClient`] sends GraphQL and REST over one pooled connection
//! and feeds every reply to the gate. Nothing here spawns `gh` for a read; the token is read once, when the client is built.

mod client;
mod rate;
mod time;

#[cfg(test)]
mod testkit;

pub use client::{ClientConfig, ClientStats, GhClient, GhError, RestReply, Token};
pub use rate::{
    Clock, DEFAULT_PAUSE_MS, Hold, MAX_PAUSE_MS, MIN_PAUSE_MS, Observed, RateBudget, RateGate,
    RateStats, is_rate_limited, system_clock,
};
