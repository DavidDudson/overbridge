//! The parts a thread is composed of. Each draws what its caller hands it and keeps no state of its own.

pub(crate) mod approval_prompt;
pub(crate) mod composer;
pub(crate) mod message;
pub(crate) mod plan_list;
pub(crate) mod samples;
pub(crate) mod tool_call;
