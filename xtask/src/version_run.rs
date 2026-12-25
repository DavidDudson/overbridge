use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use crate::version::{self, Tree};

const JSONS: [&str; 4] = [
    ".claude-plugin/marketplace.json",
    "plugin/.claude-plugin/plugin.json",
    "plugin-review/.claude-plugin/plugin.json",
    "mods/.claude-plugin/marketplace.json",
];

fn read_tree(root: &Path) -> io::Result<Tree> {
    let mut manifests = vec![PathBuf::from("xtask/Cargo.toml")];

    for entry in std::fs::read_dir(root.join("crates"))? {
        manifests.push(
            PathBuf::from("crates")
                .join(entry?.file_name())
                .join("Cargo.toml"),
        );
    }

    manifests.sort();

    let members = manifests
        .iter()
        .filter_map(|path| {
            let text = std::fs::read_to_string(root.join(path)).ok()?;

            Some((path.display().to_string(), text))
        })
        .collect();
    let jsons = JSONS
        .iter()
        .filter_map(|path| {
            Some((
                (*path).to_owned(),
                std::fs::read_to_string(root.join(path)).ok()?,
            ))
        })
        .collect();

    Ok(Tree {
        root: std::fs::read_to_string(root.join("Cargo.toml"))?,
        members,
        lock: std::fs::read_to_string(root.join("Cargo.lock"))?,
        flake: std::fs::read_to_string(root.join("flake.nix"))?,
        jsons,
    })
}

/// `version-check [--root <dir>] [<binary>...]`: the declared versions agree and each binary reports the source
/// version.
pub(crate) fn check(
    rest: &[String],
    default_root: &Path,
    out: &mut impl Write,
) -> io::Result<ExitCode> {
    let (root, bins) = match rest {
        [flag, dir, bins @ ..] if flag == "--root" => (PathBuf::from(dir), bins),
        bins => (default_root.to_path_buf(), bins),
    };
    let tree = read_tree(&root)?;
    let mut found = version::problems(&tree);
    let want = version::source_version(&tree.root).unwrap_or_default();

    for bin in bins {
        let output = Command::new(bin).arg("--version").output()?;
        let text = String::from_utf8_lossy(&output.stdout);

        found.extend(version::binary_problem(&want, bin, &text));
    }

    for line in &found {
        writeln!(out, "{line}")?;
    }

    if found.is_empty() {
        writeln!(out, "version: ok ({want})")?;
    }

    Ok(if found.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn zero_padded(part: &str) -> bool {
    part.len() > 1 && part.starts_with('0') && part.bytes().all(|byte| byte.is_ascii_digit())
}

fn is_version(text: &str) -> bool {
    let (core, pre) = text
        .split_once('-')
        .map_or((text, None), |(core, pre)| (core, Some(pre)));
    let parts: Vec<&str> = core.split('.').collect();
    let numbered = parts.len() == 3
        && parts.iter().all(|part| {
            !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()) && !zero_padded(part)
        });

    numbered
        && pre.is_none_or(|pre| {
            pre.split('.').all(|part| {
                !part.is_empty()
                    && !zero_padded(part)
                    && part
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            })
        })
}

/// `version-set <X.Y.Z[-pre]> [--root <dir>]`: writes the root manifest, lock file and any plugin JSON version.
pub(crate) fn set(
    rest: &[String],
    default_root: &Path,
    out: &mut impl Write,
) -> io::Result<ExitCode> {
    let (new, root) = match rest {
        [new] => (new, default_root.to_path_buf()),
        [new, flag, dir] if flag == "--root" => (new, PathBuf::from(dir)),
        _ => return Ok(ExitCode::from(2)),
    };
    if !is_version(new) {
        writeln!(out, "xtask: {new} is not X.Y.Z[-pre]")?;
        return Ok(ExitCode::from(2));
    }

    let tree = read_tree(&root)?;
    let names = version::member_names(&tree);

    std::fs::write(root.join("Cargo.toml"), version::set_root(&tree.root, new))?;
    std::fs::write(
        root.join("Cargo.lock"),
        version::set_lock(&tree.lock, &names, new),
    )?;

    for (path, text) in &tree.jsons {
        std::fs::write(root.join(path), version::set_json(text, new))?;
    }

    Ok(ExitCode::SUCCESS)
}
