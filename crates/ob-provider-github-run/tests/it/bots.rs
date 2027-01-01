//! The review bots as the binaries link them.

/// The bots the binaries link.
pub(crate) const BOTS: ob_prlist::Bots = ob_prlist::Bots(&[
    ob_provider_copilot_run::BOT,
    ob_provider_coderabbit_run::BOT,
]);
