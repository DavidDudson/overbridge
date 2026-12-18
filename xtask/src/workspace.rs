//! The shell: read the workspace from disk and `cargo metadata`, feed the rules.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

use crate::config::{Arch, ExpectBudget};
use crate::rules::layers::CrateInfo;
use crate::rules::ratchet::{self, Counted};
use crate::rules::{
    budget, constructors, errors, files, layers, manifest, modules, primitives, shape, visibility,
};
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

/// Reads the workspace crates and their workspace-internal dependencies from `cargo metadata --no-deps`.
///
/// # Errors
/// Returns an error when `json` is not valid `cargo metadata` output.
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
    budgets: ExpectBudget,
    template: String,
    crates: Vec<CrateInfo>,
    manifests: BTreeMap<String, String>,
    dirs: BTreeMap<String, PathBuf>,
    src: BTreeMap<String, Vec<source::File>>,
    lines: Vec<(String, usize)>,
    escapes: BTreeMap<String, usize>,
    found: Vec<Violation>,
}

fn scan(root: &Path) -> Result<Scanned, Failure> {
    let config = Arch::parse("arch/arch.toml", &read(&root.join("arch/arch.toml"))?)?;
    let budgets = ExpectBudget::parse(
        "arch/expect-budget.toml",
        &read(&root.join("arch/expect-budget.toml"))?,
    )?;
    let template = read(&root.join("clippy.core.toml"))?;
    let crates = parse_metadata(&metadata_json(root)?, root)?;
    let mut scanned = Scanned {
        config,
        budgets,
        template,
        crates: Vec::new(),
        manifests: BTreeMap::new(),
        dirs: BTreeMap::new(),
        src: BTreeMap::new(),
        lines: Vec::new(),
        escapes: BTreeMap::new(),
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
        let mut escapes: usize = src.iter().map(budget::count).sum();
        scanned.lines.extend(
            src.iter()
                .map(|file| (file.path().to_owned(), file.line_count())),
        );
        for extra in ["tests", "examples", "benches"] {
            let more = parse_all(root, &dir.join(extra), &mut scanned.found)?;
            escapes = more
                .iter()
                .map(budget::count)
                .fold(escapes, usize::saturating_add);
            scanned.lines.extend(
                more.iter()
                    .map(|file| (file.path().to_owned(), file.line_count())),
            );
        }
        scanned.escapes.insert(krate.name.clone(), escapes);
        scanned.src.insert(krate.name.clone(), src);
        scanned.dirs.insert(krate.name.clone(), dir);
    }
    scanned.crates = crates;
    Ok(scanned)
}

fn src_dir(root: &Path, scanned: &Scanned, krate: &str) -> String {
    scanned
        .dirs
        .get(krate)
        .map_or_else(String::new, |dir| relative(root, &dir.join("src")))
}

fn cycle_groups(root: &Path, scanned: &Scanned, krate: &str) -> Vec<Vec<String>> {
    let files = scanned.src.get(krate).map_or(&[][..], Vec::as_slice);
    modules::cycles(&modules::graph(&src_dir(root, scanned, krate), files))
}

/// The sites of every error-shape family in one crate's non-test files, in `errors::FAMILIES` order.
fn error_sites_of(src: &[source::File]) -> Vec<Vec<Violation>> {
    let test_only = errors::test_only_modules(src);
    errors::FAMILIES
        .iter()
        .map(|family| {
            src.iter()
                .filter(|func| !errors::is_test_file(func.path(), &test_only))
                .flat_map(family.check)
                .collect()
        })
        .collect()
}

/// Each error-shape family's per-crate site counts against its ceilings in `arch/arch.toml`.
fn error_ceilings(sites: &[Vec<(&CrateInfo, Vec<Violation>)>], config: &Arch) -> Vec<Violation> {
    let mut found = Vec::new();
    for (family, per_crate) in errors::FAMILIES.iter().zip(sites) {
        let counts: Vec<Counted<'_>> = per_crate
            .iter()
            .map(|(krate, found_here)| Counted {
                krate: &krate.name,
                manifest: &krate.manifest,
                actual: found_here.len(),
                detail: errors::detail(found_here),
            })
            .collect();
        found.extend(ratchet::check(
            (family.rule, family.stale),
            family.what,
            family.table,
            &counts,
            (family.ceilings)(config),
        ));
    }
    found
}

/// Runs every rule over the workspace at `root`; the result is sorted by path and line.
///
/// # Errors
/// Returns an error when the workspace cannot be scanned: `cargo metadata`, the config or a source file cannot be read or parsed.
pub fn run_arch(root: &Path) -> Result<Vec<Violation>, Failure> {
    let mut scanned = scan(root)?;
    let mut found = std::mem::take(&mut scanned.found);
    let mut cycle_counts = Vec::new();
    let mut surfaces = Vec::new();
    let mut sizes = BTreeMap::new();
    let mut error_sites: Vec<Vec<(&CrateInfo, Vec<Violation>)>> =
        errors::FAMILIES.iter().map(|_| Vec::new()).collect();
    let groups: Vec<Vec<Vec<String>>> = scanned
        .crates
        .iter()
        .map(|other| cycle_groups(root, &scanned, &other.name))
        .collect();
    for (krate, groups) in scanned.crates.iter().zip(&groups) {
        let empty = Vec::new();
        let src = scanned.src.get(&krate.name).unwrap_or(&empty);
        found.extend(budget::check(
            &krate.name,
            &krate.manifest,
            scanned.escapes.get(&krate.name).copied().unwrap_or(0),
            &scanned.budgets,
        ));
        for (slot, sites) in error_sites.iter_mut().zip(error_sites_of(src)) {
            slot.push((krate, sites));
        }
        found.extend(shape::deref_newtype(src));
        for file in src {
            found.extend(shape::trait_size(
                file,
                &krate.name,
                &scanned.config.trait_size,
            ));
        }
        sizes.extend(shape::trait_sizes(src, &krate.name));
        cycle_counts.push(modules::counted(&krate.name, &krate.manifest, groups));
        let surface: Vec<_> = src.iter().map(visibility::surface).collect();
        surfaces.push((
            krate,
            surface.iter().map(|entry| entry.items.len()).sum::<usize>(),
            surface.iter().map(|entry| entry.modules).sum::<usize>(),
        ));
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
    found.extend(shape::trait_ceilings_stale(
        &sizes,
        &scanned.config.trait_size,
    ));
    found.extend(modules::check(&cycle_counts, &scanned.config.module_cycles));
    found.extend(error_ceilings(&error_sites, &scanned.config));
    let counted = |pick: fn(&(&CrateInfo, usize, usize)) -> usize| -> Vec<Counted<'_>> {
        surfaces
            .iter()
            .map(|entry| Counted {
                krate: &entry.0.name,
                manifest: &entry.0.manifest,
                actual: pick(entry),
                detail: String::new(),
            })
            .collect()
    };
    found.extend(visibility::check_items(
        &counted(|entry| entry.1),
        &scanned.config.pub_budget,
    ));
    found.extend(visibility::check_mods(
        &counted(|entry| entry.2),
        &scanned.config.pub_mod,
    ));
    found.extend(files::check(&scanned.lines, &scanned.config.file_lines));
    found.extend(layers::check(
        &scanned.crates,
        &scanned.config,
        &scanned.manifests,
    ));
    found.extend(layers::fan_out(&scanned.crates, &scanned.config));
    found.sort();
    Ok(found)
}

/// The numbers behind the ceilings, for `cargo xtask arch --report`: every cycle group, the `pub` items no
/// other crate names, and the files over 600 lines. Informational; nothing here fails the build.
///
/// # Errors
/// Returns an error when the workspace cannot be scanned: `cargo metadata`, the config or a source file cannot be read or parsed.
pub fn report(root: &Path) -> Result<Vec<String>, Failure> {
    let scanned = scan(root)?;
    let mut idents: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for (name, files) in &scanned.src {
        let set = idents.entry(name).or_default();
        for file in files {
            set.extend(visibility::idents(file));
        }
    }
    let mut out = Vec::new();
    for krate in &scanned.crates {
        for group in cycle_groups(root, &scanned, &krate.name) {
            out.push(format!("cycle {}: {}", krate.name, group.join(" <-> ")));
        }
    }
    for krate in &scanned.crates {
        let names: Vec<String> = scanned.src.get(&krate.name).map_or_else(Vec::new, |fs| {
            fs.iter()
                .flat_map(|source| visibility::surface(source).items)
                .collect()
        });
        let elsewhere: BTreeSet<String> = idents
            .iter()
            .filter(|(crate_name, _)| **crate_name != krate.name)
            .flat_map(|(_, rows)| rows.iter().cloned())
            .collect();
        out.push(format!(
            "pub {}: {} items, {} not named by another crate",
            krate.name,
            names.len(),
            visibility::unused_outside(&names, &elsewhere)
        ));
    }
    for (path, lines) in files::longest(&scanned.lines, 600) {
        out.push(format!("lines {path}: {lines}"));
    }
    Ok(out)
}
