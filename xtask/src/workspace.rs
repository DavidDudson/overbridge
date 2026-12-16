//! The shell: read the workspace from disk and `cargo metadata`, feed the rules.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

use crate::config::{ArchConfig, ErrorBudget, ExpectBudget};
use crate::rules::layers::CrateInfo;
use crate::rules::{budget, constructors, errors, layers, manifest, primitives, shape};
use crate::source::SourceFile;
use crate::{Violation, XtaskError};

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
pub fn parse_metadata(json: &str, root: &Path) -> Result<Vec<CrateInfo>, XtaskError> {
    let metadata: Metadata = serde_json::from_str(json)?;
    let names: Vec<&str> = metadata.packages.iter().map(|p| p.name.as_str()).collect();
    let mut crates: Vec<CrateInfo> = metadata
        .packages
        .iter()
        .map(|p| CrateInfo {
            name: p.name.clone(),
            manifest: relative(root, Path::new(&p.manifest_path)),
            deps: p
                .dependencies
                .iter()
                .filter(|d| {
                    d.path.is_some()
                        && d.kind.as_deref() != Some("dev")
                        && names.contains(&d.name.as_str())
                })
                .map(|d| d.name.clone())
                .collect(),
        })
        .collect();
    crates.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(crates)
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .display()
        .to_string()
}

fn read(path: &Path) -> Result<String, XtaskError> {
    fs::read_to_string(path).map_err(|source| XtaskError::Io {
        path: path.display().to_string(),
        source,
    })
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n == "fixtures") {
                continue;
            }
            rust_files(&path, out);
        } else if path.extension().is_some_and(|x| x == "rs") {
            out.push(path);
        }
    }
}

fn parse_all(
    root: &Path,
    dir: &Path,
    found: &mut Vec<Violation>,
) -> Result<Vec<SourceFile>, XtaskError> {
    let mut paths = Vec::new();
    rust_files(dir, &mut paths);
    let mut files = Vec::new();
    for path in paths {
        match SourceFile::parse(&relative(root, &path), &read(&path)?) {
            Ok(file) => files.push(file),
            Err(violation) => found.push(violation),
        }
    }
    Ok(files)
}

fn metadata_json(root: &Path) -> Result<String, XtaskError> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .args(["metadata", "--no-deps", "--format-version", "1", "--locked"])
        .current_dir(root)
        .output()
        .map_err(|e| XtaskError::Metadata(e.to_string()))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(XtaskError::Metadata(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ))
    }
}

/// Runs every rule over the workspace at `root`; the result is sorted by path and line.
pub fn run_arch(root: &Path) -> Result<Vec<Violation>, XtaskError> {
    let config = ArchConfig::parse("arch/arch.toml", &read(&root.join("arch/arch.toml"))?)?;
    let budgets = ExpectBudget::parse(
        "arch/expect-budget.toml",
        &read(&root.join("arch/expect-budget.toml"))?,
    )?;
    let error_budgets = ErrorBudget::parse(
        "arch/error-budget.toml",
        &read(&root.join("arch/error-budget.toml"))?,
    )?;
    let template = read(&root.join("clippy.core.toml"))?;
    let crates = parse_metadata(&metadata_json(root)?, root)?;

    let mut found = Vec::new();
    let mut manifests = BTreeMap::new();
    for krate in &crates {
        let dir = root
            .join(&krate.manifest)
            .parent()
            .map_or_default(Path::to_path_buf);
        let text = read(&root.join(&krate.manifest))?;
        found.extend(manifest::lints_workspace(&krate.manifest, &text));
        found.extend(manifest::machete_comments(&krate.manifest, &text));
        manifests.insert(krate.name.clone(), text);

        let core = config.core.crates.contains(&krate.name);
        let src = parse_all(root, &dir.join("src"), &mut found)?;
        let mut escapes: usize = src.iter().map(budget::count).sum();
        for extra in ["tests", "examples", "benches"] {
            escapes += parse_all(root, &dir.join(extra), &mut found)?
                .iter()
                .map(budget::count)
                .sum::<usize>();
        }
        found.extend(budget::check(
            &krate.name,
            &krate.manifest,
            escapes,
            &budgets,
        ));

        let test_only = errors::test_only_modules(&src);
        for (rule, check) in errors::RULES {
            let sites = src
                .iter()
                .filter(|f| !errors::is_test_file(&f.path, &test_only))
                .flat_map(check)
                .collect();
            found.extend(errors::over_budget(
                &krate.name,
                &krate.manifest,
                rule,
                sites,
                &error_budgets,
            ));
        }

        found.extend(shape::deref_newtype(&src));
        for file in &src {
            found.extend(shape::trait_size(file, &krate.name, &config.trait_size));
        }
        if core {
            let clippy = dir.join("clippy.toml");
            let actual = fs::read_to_string(&clippy).ok();
            found.extend(manifest::core_clippy(
                &relative(root, &clippy),
                &template,
                actual.as_deref(),
            ));
            found.extend(constructors::check(&src));
            for file in &src {
                if !config.core.raw_ok.contains(&krate.name) {
                    found.extend(primitives::check(file));
                }
                found.extend(shape::mut_self(file));
                found.extend(shape::dyn_in_core(file));
            }
        }
    }
    found.extend(layers::check(&crates, &config, &manifests));
    found.sort();
    Ok(found)
}
