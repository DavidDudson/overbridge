//! One test crate for the check flow: the shared fixture is used by every module, so nothing in it is dead.

#[cfg(test)]
mod agent;
#[cfg(test)]
mod fails_on_base;
#[cfg(test)]
mod flow;
#[cfg(test)]
mod inbox;
#[cfg(test)]
mod pre_commit;
#[cfg(test)]
mod shell;
#[cfg(test)]
mod signals;
#[cfg(test)]
mod support;
#[cfg(test)]
mod warm;
