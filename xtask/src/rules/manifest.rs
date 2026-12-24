use crate::Violation;

pub const LINTS: &str = "lints-workspace";
pub const MACHETE: &str = "machete-comment";
pub const CLIPPY_COPY: &str = "core-clippy";

/// There is no per-crate override.
#[must_use]
pub fn lints_workspace(path: &str, text: &str) -> Option<Violation> {
    let opted_in = text
        .parse::<toml::Table>()
        .ok()
        .and_then(|table| table.get("lints")?.get("workspace")?.as_bool());
    (opted_in != Some(true)).then(|| {
        Violation::new(
            path,
            1,
            LINTS,
            "add `[lints]` with `workspace = true`; per-crate lint levels are not allowed",
        )
    })
}

/// The `#` comment must be on the entry's own line.
#[must_use]
pub fn machete_comments(path: &str, text: &str) -> Vec<Violation> {
    let mut out = Vec::new();
    let mut in_section = false;
    let mut in_array = false;
    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.starts_with('[') && !in_array {
            in_section = line == "[package.metadata.cargo-machete]";
            continue;
        }
        if in_section && line.starts_with("ignored") {
            in_array = !line.contains(']') || line.find('[') > line.find(']');
            if !raw.contains('#') && line.contains('"') {
                out.push(Violation::new(
                    path,
                    index.saturating_add(1),
                    MACHETE,
                    "explain why this dependency is ignored with a trailing `# reason` comment",
                ));
            }
        } else if in_array {
            if line.contains(']') {
                in_array = false;
            }
            if line.contains('"') && !raw.contains('#') {
                out.push(Violation::new(
                    path,
                    index.saturating_add(1),
                    MACHETE,
                    "explain why this dependency is ignored with a trailing `# reason` comment",
                ));
            }
        }
    }
    out
}

/// The copy must be byte-for-byte, since a crate's `clippy.toml` replaces the root one. `actual` is `None` when missing.
#[must_use]
pub fn core_clippy(path: &str, template: &str, actual: Option<&str>) -> Option<Violation> {
    match actual {
        Some(text) if text == template => None,
        Some(_) => Some(Violation::new(
            path,
            1,
            CLIPPY_COPY,
            "differs from clippy.core.toml; copy the template over it",
        )),
        None => Some(Violation::new(
            path,
            1,
            CLIPPY_COPY,
            "core crate has no clippy.toml; copy clippy.core.toml here",
        )),
    }
}
