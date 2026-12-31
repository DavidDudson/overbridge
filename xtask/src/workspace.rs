use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

use crate::config::Arch;
use crate::rules::layers::CrateInfo;
use crate::rules::{constructors, layers, manifest, primitives, providers, shape, spawns};
use crate::source;
use crate::{Failure, Violation};

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    manifest_path: String,
    dependencies: Vec<Dependency>,
}

#[derive(Deserialize)]
struct Dependency {
    name: String,
    kind: Option<String>,
    path: Option<String>,
}

/// Workspace crates and their internal dependencies, from `cargo metadata --no-deps`.
///
/// # Errors
/// `json` is not valid `cargo metadata` output.
pub fn parse_metadata(json: &str, root: &Path) -> Result<Vec<CrateInfo>, Failure> {
    let metadata: Metadata = serde_json::from_str(json)?;
    let names: Vec<&str> = metadata
        .packages
        .iter()
        .map(|package| package.name.as_str())
        .collect();
    let mut crates: Vec<CrateInfo> = metadata
        .packages
        .iter()
        .map(|package| CrateInfo {
            name: package.name.clone(),
            manifest: relative(root, Path::new(&package.manifest_path)),
            deps: package
                .dependencies
                .iter()
                .filter(|dep| {
                    dep.path.is_some()
                        && dep.kind.as_deref() != Some("dev")
                        && names.contains(&dep.name.as_str())
                })
                .map(|dep| dep.name.clone())
                .collect(),
        })
        .collect();
    crates.sort_by(|left, right| left.name.cmp(&right.name));
    for krate in &mut crates {
        krate.deps.sort();
        krate.deps.dedup();
    }
    Ok(crates)
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .display()
        .to_string()
}

fn read(path: &Path) -> Result<String, Failure> {
    fs::read_to_string(path).map_err(|source| Failure::Io {
        path: path.display().to_string(),
        source,
    })
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name == "fixtures") {
                continue;
            }
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

fn parse_all(
    root: &Path,
    dir: &Path,
    found: &mut Vec<Violation>,
) -> Result<Vec<source::File>, Failure> {
    let mut paths = Vec::new();
    rust_files(dir, &mut paths);
    let mut files = Vec::new();
    for path in paths {
        match source::File::parse(&relative(root, &path), &read(&path)?) {
            Ok(file) => files.push(file),
            Err(violation) => found.push(*violation),
        }
    }
    Ok(files)
}

fn metadata_json(root: &Path) -> Result<String, Failure> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .args(["metadata", "--no-deps", "--format-version", "1", "--locked"])
        .current_dir(root)
        .output()
        .map_err(|err| Failure::Metadata(err.to_string()))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(Failure::Metadata(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ))
    }
}

struct Scanned {
    config: Arch,
    template: String,
    crates: Vec<CrateInfo>,
    manifests: BTreeMap<String, String>,
    dirs: BTreeMap<String, PathBuf>,
    src: BTreeMap<String, Vec<source::File>>,
    found: Vec<Violation>,
}

fn scan(root: &Path) -> Result<Scanned, Failure> {
    let config = Arch::parse("arch/arch.toml", &read(&root.join("arch/arch.toml"))?)?;
    let template = read(&root.join("clippy.core.toml"))?;
    let crates = parse_metadata(&metadata_json(root)?, root)?;
    let mut scanned = Scanned {
        config,
        template,
        crates: Vec::new(),
        manifests: BTreeMap::new(),
        dirs: BTreeMap::new(),
        src: BTreeMap::new(),
        found: Vec::new(),
    };
    for krate in &crates {
        let dir = root
            .join(&krate.manifest)
            .parent()
            .map_or_default(Path::to_path_buf);
        let text = read(&root.join(&krate.manifest))?;
        scanned
            .found
            .extend(manifest::lints_workspace(&krate.manifest, &text));
        scanned
            .found
            .extend(manifest::machete_comments(&krate.manifest, &text));
        scanned.manifests.insert(krate.name.clone(), text);

        let src = parse_all(root, &dir.join("src"), &mut scanned.found)?;
        for extra in ["tests", "examples", "benches"] {
            parse_all(root, &dir.join(extra), &mut scanned.found)?;
        }
        scanned.src.insert(krate.name.clone(), src);
        scanned.dirs.insert(krate.name.clone(), dir);
    }
    scanned.crates = crates;
    Ok(scanned)
}

/// Runs every rule over the workspace at `root`; sorted by path and line.
///
/// # Errors
/// `cargo metadata`, the config or a source file cannot be read or parsed.
pub fn run_arch(root: &Path) -> Result<Vec<Violation>, Failure> {
    let mut scanned = scan(root)?;
    let mut found = std::mem::take(&mut scanned.found);
    for krate in &scanned.crates {
        let empty = Vec::new();
        let src = scanned.src.get(&krate.name).unwrap_or(&empty);
        found.extend(shape::deref_newtype(src));
        if krate.name != "ob-gitrun" {
            found.extend(spawns::check(src));
        }
        if scanned.config.core.crates.contains(&krate.name) {
            let clippy = scanned.dirs.get(&krate.name).map_or_else(
                || PathBuf::from("clippy.toml"),
                |dir| dir.join("clippy.toml"),
            );
            let actual = fs::read_to_string(&clippy).ok();
            found.extend(manifest::core_clippy(
                &relative(root, &clippy),
                &scanned.template,
                actual.as_deref(),
            ));
            found.extend(constructors::check(src));
            let raw_ok = scanned.config.core.raw_ok.contains(&krate.name);
            for file in src {
                found.extend(
                    (!raw_ok)
                        .then(|| primitives::check(file))
                        .into_iter()
                        .flatten(),
                );
                found.extend(shape::mut_self(file));
                found.extend(shape::dyn_in_core(file));
            }
        }
    }
    found.extend(layers::check(
        &scanned.crates,
        &scanned.config,
        &scanned.manifests,
    ));
    found.extend(providers::deps(
        &scanned.crates,
        &scanned.config,
        &scanned.manifests,
    ));

    let engine: Vec<&source::File> = scanned
        .src
        .iter()
        .filter(|(name, _)| providers::is_engine(name))
        .flat_map(|(_, files)| files)
        .collect();

    found.extend(providers::ratchet(&engine, &scanned.config));
    found.sort();
    Ok(found)
}

/// Each crate's layer and workspace dependencies, for `cargo xtask arch --report`. Informational; nothing here fails
/// the build.
///
/// # Errors
/// `cargo metadata`, the config or a source file cannot be read or parsed.
pub fn report(root: &Path) -> Result<Vec<String>, Failure> {
    let scanned = scan(root)?;
    Ok(scanned
        .crates
        .iter()
        .map(|krate| {
            let layer = scanned
                .config
                .layers
                .get(&krate.name)
                .map_or_else(|| "unmapped".to_owned(), ToString::to_string);
            format!(
                "layer {}: {layer}, depends on [{}]",
                krate.name,
                krate.deps.join(", ")
            )
        })
        .collect())
}
