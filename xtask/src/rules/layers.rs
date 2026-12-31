use std::collections::{BTreeMap, BTreeSet};

use crate::Violation;
use crate::config::Arch;

pub const EDGE: &str = "layer-edge";
pub const UNMAPPED: &str = "layer-unmapped";
pub const STALE: &str = "layer-stale";

pub const UNNAMED: &str = "layer-unnamed";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrateInfo {
    pub name: String,
    pub manifest: String,
    /// Normal and build dependencies, not dev.
    pub deps: Vec<String>,
}

/// Every edge must go to a strictly lower layer; `manifest_text` locates the dependency line.
#[must_use]
pub fn check(
    crates: &[CrateInfo],
    config: &Arch,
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

pub(crate) fn dep_line(manifest: &str, dep: &str) -> usize {
    manifest
        .lines()
        .position(|line| {
            let trimmed = line.trim_start();
            trimmed
                .strip_prefix(dep)
                .is_some_and(|rest| rest.starts_with([' ', '=', '.']))
        })
        .map_or(1, |index| index.saturating_add(1))
}
