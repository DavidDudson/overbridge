//! One test crate for the check flow: the shared fixture is used by every module, so nothing in it is dead.

#[cfg(test)]
mod agent;
#[cfg(test)]
mod flow;
mod pre_commit;
#[cfg(test)]
mod shell;
#[cfg(test)]
mod signals;
#[cfg(test)]
mod support;
