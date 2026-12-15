//! `layer-edge`, `layer-unmapped`, `layer-stale`: the dependency graph against `arch/arch.toml`.

use std::collections::BTreeMap;

use crate::Violation;
use crate::config::ArchConfig;

/// Rule id: a crate depends on one that is not in a lower layer.
pub const EDGE: &str = "layer-edge";
/// Rule id: a workspace crate is missing from the layer map.
pub const UNMAPPED: &str = "layer-unmapped";
/// Rule id: the layer map names a crate that is not in the workspace.
pub const STALE: &str = "layer-stale";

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
                    .map_or(1, |t| dep_line(t, dep));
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
        if !crates.iter().any(|c| &c.name == name) {
            out.push(Violation::new(
                "arch/arch.toml",
                1,
                STALE,
                format!("{name} is in [layers] but not in the workspace"),
            ));
        }
    }
    out
}

fn dep_line(manifest: &str, dep: &str) -> usize {
    manifest
        .lines()
        .position(|l| {
            let t = l.trim_start();
            t.strip_prefix(dep)
                .is_some_and(|rest| rest.starts_with([' ', '=', '.']))
        })
        .map_or(1, |i| i + 1)
}
