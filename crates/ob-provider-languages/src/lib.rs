//! Languages with no tooling of their own, so no provider descriptor: only the files they are.

pub const JSON: &[&str] = &["json"];
pub const TOML: &[&str] = &["toml"];
pub const YAML: &[&str] = &["yaml", "yml"];
pub const MARKDOWN: &[&str] = &["md"];
pub const SHELL: &[&str] = &["sh", "bash", "zsh"];
pub const NIX: &[&str] = &["nix"];

/// Every list of extensions a window colours.
pub const COLOURED: &[&[&str]] = &[JSON, TOML, YAML, MARKDOWN, SHELL, NIX];
