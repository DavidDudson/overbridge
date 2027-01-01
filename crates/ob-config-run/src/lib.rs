//! The resolved config of a checkout, for the commands and obd that read it.

pub mod checkout;
pub mod config_get;
pub mod diff_settings;

pub use checkout::{ProviderConfig, provider_config};
