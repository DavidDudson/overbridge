//! `cargo xtask version-check` and `version-set`: the app version has one source, `[workspace.package]` in the root `Cargo.toml`.
//!
//! Every crate (the GUI ones too) inherits it, `Cargo.lock` repeats it for each workspace crate, `flake.nix` reads it, and the plugin JSON files
//! carry no version of their own (a `version` key there must equal it). Protocol, schema and mod versions are independent and not read here.

/// The files that declare or repeat the app version, read once so the checks stay pure.
pub(crate) struct Tree {
    pub root: String,
    /// Path and text of each workspace member manifest.
    pub members: Vec<(String, String)>,
    pub lock: String,
    pub flake: String,
    /// Path and text of each plugin or marketplace JSON file.
    pub jsons: Vec<(String, String)>,
}

/// The `[workspace.package]` version of a root manifest.
pub(crate) fn source_version(root: &str) -> Option<String> {
    let table = root.parse::<toml::Table>().ok()?;

    table
        .get("workspace")?
        .get("package")?
        .get("version")?
        .as_str()
        .map(str::to_owned)
}

/// The package name of each member, and a problem for each member that does not inherit the version.
fn members(tree: &Tree) -> (Vec<String>, Vec<String>) {
    let mut names = Vec::new();
    let mut found = Vec::new();

    for (path, text) in &tree.members {
        let Some(package) = text
            .parse::<toml::Table>()
            .ok()
            .and_then(|table| table.get("package").cloned())
        else {
            continue;
        };

        if let Some(name) = package.get("name").and_then(toml::Value::as_str) {
            names.push(name.to_owned());
        }

        let inherits = package
            .get("version")
            .and_then(|version| version.get("workspace"))
            .and_then(toml::Value::as_bool)
            == Some(true);

        if !inherits {
            found.push(format!(
                "{path}: version must be `version.workspace = true`"
            ));
        }
    }

    (names, found)
}

fn lock_problems(lock: &str, names: &[String], want: &str) -> Vec<String> {
    let Some(packages) = lock.parse::<toml::Table>().ok().and_then(|table| {
        table
            .get("package")
            .and_then(toml::Value::as_array)
            .cloned()
    }) else {
        return vec!["Cargo.lock: unreadable".to_owned()];
    };

    packages
        .iter()
        .filter(|package| package.get("source").is_none())
        .filter_map(|package| {
            let name = package.get("name")?.as_str()?;
            let version = package.get("version")?.as_str()?;

            (names.iter().any(|member| member == name) && version != want)
                .then(|| format!("Cargo.lock: {name} is {version}, the source is {want}"))
        })
        .collect()
}

fn flake_problems(flake: &str) -> Vec<String> {
    let mut found = Vec::new();

    if !flake.contains("fromTOML") {
        found.push(
            "flake.nix: must read the version from Cargo.toml (builtins.fromTOML)".to_owned(),
        );
    }

    for (index, line) in flake.lines().enumerate() {
        let numbered_name = line.contains("name = \"")
            && line.as_bytes().windows(2).any(|pair| {
                pair.first() == Some(&b'-') && pair.last().is_some_and(u8::is_ascii_digit)
            });

        if line.contains("version = \"") || numbered_name {
            found.push(format!(
                "flake.nix:{}: a literal version; use the one read from Cargo.toml",
                index.saturating_add(1)
            ));
        }
    }

    found
}

fn json_problems(jsons: &[(String, String)], want: &str) -> Vec<String> {
    let mut found = Vec::new();

    for (path, text) in jsons {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
            found.push(format!("{path}: unreadable"));
            continue;
        };
        let entries = value
            .get("plugins")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .chain(std::iter::once(&value));

        for entry in entries {
            if let Some(version) = entry.get("version").and_then(serde_json::Value::as_str)
                && version != want
            {
                found.push(format!(
                    "{path}: version is {version}, the source is {want}"
                ));
            }
        }
    }

    found
}

/// Every place that disagrees with the source version; empty when the tree is consistent.
pub(crate) fn problems(tree: &Tree) -> Vec<String> {
    let Some(want) = source_version(&tree.root) else {
        return vec!["Cargo.toml: no [workspace.package] version".to_owned()];
    };
    let (names, mut found) = members(tree);

    found.extend(lock_problems(&tree.lock, &names, &want));
    found.extend(flake_problems(&tree.flake));
    found.extend(json_problems(&tree.jsons, &want));

    found
}

/// A problem when a built binary does not report the source version, or its store path names 0.0.0.
pub(crate) fn binary_problem(want: &str, path: &str, output: &str) -> Option<String> {
    let reported = output.split_whitespace().last().unwrap_or_default();

    if path.contains("0.0.0") {
        return Some(format!("{path}: the store path names 0.0.0"));
    }

    (reported != want).then(|| format!("{path}: reports {reported:?}, the source is {want}"))
}

fn replace_value(line: &str, version: &str) -> String {
    line.split_once('"').map_or_else(
        || line.to_owned(),
        |(head, _)| format!("{head}\"{version}\""),
    )
}

/// A line split into its text and its line ending.
fn split_eol(line: &str) -> (&str, &str) {
    let body = line.trim_end_matches(['\n', '\r']);

    (body, line.strip_prefix(body).unwrap_or_default())
}

/// `text` with each line that `wanted` accepts rewritten to `version`.
fn rewrite(text: &str, version: &str, mut wanted: impl FnMut(&str) -> bool) -> String {
    let mut out = String::new();

    for line in text.split_inclusive('\n') {
        let (body, eol) = split_eol(line);

        if wanted(body) {
            out.push_str(&replace_value(body, version));
            out.push_str(eol);
        } else {
            out.push_str(line);
        }
    }

    out
}

/// The root manifest with `[workspace.package]` set to `version`.
pub(crate) fn set_root(root: &str, version: &str) -> String {
    let mut in_package = false;

    rewrite(root, version, |body| {
        if body.starts_with('[') {
            in_package = body.trim_end() == "[workspace.package]";
        }

        in_package && body.starts_with("version = \"")
    })
}

/// The lock file with each workspace crate (no `source`) at `version`.
pub(crate) fn set_lock(lock: &str, names: &[String], version: &str) -> String {
    let blocks: Vec<String> = lock
        .split("\n[[package]]\n")
        .map(|block| {
            let own = block.lines().any(|line| {
                line.strip_prefix("name = \"")
                    .and_then(|rest| rest.strip_suffix('"'))
                    .is_some_and(|name| names.iter().any(|member| member == name))
            }) && !block.lines().any(|line| line.starts_with("source = "));

            if own {
                rewrite(block, version, |body| body.starts_with("version = \""))
            } else {
                block.to_owned()
            }
        })
        .collect();

    blocks.join("\n[[package]]\n")
}

/// A plugin JSON file with every `"version"` string set to `version`.
pub(crate) fn set_json(text: &str, version: &str) -> String {
    let mut out = String::new();

    for line in text.split_inclusive('\n') {
        let (body, eol) = split_eol(line);
        let trimmed = body.trim_start();

        if trimmed.starts_with("\"version\": \"") {
            let indent = body.strip_suffix(trimmed).unwrap_or_default();
            let comma = if trimmed.ends_with(',') { "," } else { "" };

            out.push_str(indent);
            out.push_str("\"version\": \"");
            out.push_str(version);
            out.push('"');
            out.push_str(comma);
            out.push_str(eol);
        } else {
            out.push_str(line);
        }
    }

    out
}

/// The package name of each member manifest.
pub(crate) fn member_names(tree: &Tree) -> Vec<String> {
    members(tree).0
}
