//! Build variables, longer words and linked provider crates are not mentions.
const VERSION: &str = env!("CARGO_PKG_VERSION");
const WORDS: &str = "anxious cargoes";
use ob_provider_nx::PROVIDER;
use ob_provider_cargo::PROVIDER as BUILD;
