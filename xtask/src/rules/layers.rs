//! `layer-edge`, `layer-unmapped`, `layer-stale`: the dependency graph against `arch/arch.toml`.

use std::collections::{BTreeMap, BTreeSet};

use crate::Violation;
use crate::config::ArchConfig;
use crate::rules::ratchet::{self, Counted};

/// Rule id: a crate depends on one that is not in a lower layer.
pub const EDGE: &str = "layer-edge";
/// Rule id: a workspace crate is missing from the layer map.
pub const UNMAPPED: &str = "layer-unmapped";
/// Rule id: the layer map names a crate that is not in the workspace.
pub const STALE: &str = "layer-stale";

/// Rule id: a layer number has no name in `[layer-names]`.
pub const UNNAMED: &str = "layer-unnamed";
/// Rule id: a crate depends on more workspace crates than its ceiling.
pub const FAN_OUT: &str = "fan-out";
/// Rule id: a fan-out ceiling is higher than the crate's real count.
pub const FAN_OUT_STALE: &str = "fan-out-stale";

/// One workspace crate as `cargo metadata` reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrateInfo {
    /// Package name.
    pub name: String,
    /// Manifest path relative to the repo root.
    pub manifest: String,
    /// Workspace crates it depends on (normal and build dependencies, not dev).
    pub deps: Vec<String>,
}

/// Checks every edge goes to a strictly lower layer. `manifest_text` locates the dependency line.
#[must_use]
pub fn check(
    crates: &[CrateInfo],
    config: &ArchConfig,
    manifest_text: &BTreeMap<String, String>,
) -> Vec<Violation> {
    let mut out = Vec::new();
    for krate in crates {
        let Some(layer) = config.layers.get(&krate.name) else {
            out.push(Violation::new(
                &krate.manifest,
                1,
                UNMAPPED,
                format!("{} is not in arch/arch.toml [layers]", krate.name),
            ));
            continue;
        };
        for dep in &krate.deps {
            let Some(dep_layer) = config.layers.get(dep) else {
                continue;
            };
            if dep_layer >= layer {
                let line = manifest_text
                    .get(&krate.name)
                    .map_or(1, |table| dep_line(table, dep));
                out.push(Violation::new(
                    &krate.manifest,
                    line,
                    EDGE,
                    format!("{} (layer {layer}) depends on {dep} (layer {dep_layer}); edges go to lower layers only", krate.name),
                ));
            }
        }
    }
    for name in config.layers.keys() {
        if !crates.iter().any(|member| &member.name == name) {
            out.push(Violation::new(
                "arch/arch.toml",
                1,
                STALE,
                format!("{name} is in [layers] but not in the workspace"),
            ));
        }
    }
    let used: BTreeSet<u8> = config.layers.values().copied().collect();
    for layer in used {
        if !config.layer_names.contains_key(&layer.to_string()) {
            out.push(Violation::new(
                "arch/arch.toml",
                1,
                UNNAMED,
                format!("layer {layer} has no name in [layer-names]; say what it is for"),
            ));
        }
    }
    out
}

/// Checks every crate's workspace dependency count against `[fan-out]`.
#[must_use]
pub fn fan_out(crates: &[CrateInfo], config: &ArchConfig) -> Vec<Violation> {
    let counted: Vec<Counted<'_>> = crates
        .iter()
        .map(|member| Counted {
            krate: &member.name,
            manifest: &member.manifest,
            actual: member.deps.len(),
            detail: format!("; depends on {}", member.deps.join(", ")),
        })
        .collect();
    ratchet::check(
        (FAN_OUT, FAN_OUT_STALE),
        "workspace dependencies",
        "fan-out",
        &counted,
        &config.fan_out,
    )
}

fn dep_line(manifest: &str, dep: &str) -> usize {
    manifest
        .lines()
        .position(|line| {
            let trimmed = line.trim_start();
            trimmed
                .strip_prefix(dep)
                .is_some_and(|rest| rest.starts_with([' ', '=', '.']))
        })
        .map_or(1, |index| index + 1)
}
