use std::path::{Path, PathBuf};
use std::process::Command;

use rstest::rstest;

const ROOT: &str = "[workspace]\nmembers = [\"crates/*\"]\n\n[workspace.package]\nversion = \"2.0.0\"\nedition = \"2024\"\n";
const MEMBER: &str = "[package]\nname = \"app\"\nversion.workspace = true\n";
const LOCK: &str = "version = 4\n\n[[package]]\nname = \"app\"\nversion = \"2.0.0\"\n\n[[package]]\nname = \"serde\"\nversion = \"1.0.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n";
const FLAKE: &str = "let version = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).workspace.package.version; in { pname = \"app\"; inherit version; name = \"app-${version}\"; }\n";
const JSON: &str = "{\n  \"name\": \"overbridge\",\n  \"description\": \"Skills\"\n}\n";

fn tree(name: &str, files: [(&str, &str); 6]) -> Result<PathBuf, std::io::Error> {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("version")
        .join(name);

    if root.exists() {
        std::fs::remove_dir_all(&root)?;
    }

    for (path, text) in files {
        let file = root.join(path);

        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }

        std::fs::write(file, text)?;
    }

    Ok(root)
}

const fn good<'a>() -> [(&'a str, &'a str); 6] {
    [
        ("Cargo.toml", ROOT),
        ("crates/app/Cargo.toml", MEMBER),
        ("Cargo.lock", LOCK),
        ("flake.nix", FLAKE),
        ("plugin/.claude-plugin/plugin.json", JSON),
        (".claude-plugin/marketplace.json", JSON),
    ]
}

fn xtask(args: &[&str]) -> Result<(i32, String), std::io::Error> {
    let out = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(args)
        .output()?;

    Ok((
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    ))
}

fn check(root: &Path) -> Result<(i32, String), std::io::Error> {
    xtask(&["version-check", "--root", &root.display().to_string()])
}

#[test]
fn a_consistent_tree_passes() -> Result<(), std::io::Error> {
    let root = tree("ok", good())?;

    assert_eq!(check(&root)?, (0, "version: ok (2.0.0)\n".to_owned()));

    Ok(())
}

#[rstest]
#[case::member_literal(
    "crates/app/Cargo.toml",
    "[package]\nname = \"app\"\nversion = \"2.0.0\"\n",
    "crates/app/Cargo.toml: version must be `version.workspace = true`\n"
)]
#[case::lock_behind(
    "Cargo.lock",
    "[[package]]\nname = \"app\"\nversion = \"1.142.3\"\n",
    "Cargo.lock: app is 1.142.3, the source is 2.0.0\n"
)]
#[case::flake_literal(
    "flake.nix",
    "let v = builtins.fromTOML \"\"; in { pname = \"app\"; version = \"0.0.0\"; }\n",
    "flake.nix:1: a literal version; use the one read from Cargo.toml\n"
)]
#[case::flake_numbered_name(
    "flake.nix",
    "# fromTOML\n{ name = \"app-0.1.0\"; }\n",
    "flake.nix:2: a literal version; use the one read from Cargo.toml\n"
)]
#[case::flake_ignores_toml(
    "flake.nix",
    "{ pname = \"app\"; }\n",
    "flake.nix: must read the version from Cargo.toml (builtins.fromTOML)\n"
)]
#[case::plugin_version(
    "plugin/.claude-plugin/plugin.json",
    "{\n  \"version\": \"1.0.0\"\n}\n",
    "plugin/.claude-plugin/plugin.json: version is 1.0.0, the source is 2.0.0\n"
)]
#[case::marketplace_entry(
    ".claude-plugin/marketplace.json",
    "{\"plugins\": [{\"name\": \"a\", \"version\": \"0.3.0\"}]}",
    ".claude-plugin/marketplace.json: version is 0.3.0, the source is 2.0.0\n"
)]
fn a_disagreeing_place_is_named(
    #[case] path: &str,
    #[case] text: &str,
    #[case] want: &str,
) -> Result<(), std::io::Error> {
    let mut files = good();

    for entry in &mut files {
        if entry.0 == path {
            entry.1 = text;
        }
    }

    let root = tree(
        &format!("bad-{}-{}", path.replace('/', "_"), text.len()),
        files,
    )?;
    assert_eq!(check(&root)?, (1, want.to_owned()));

    Ok(())
}

#[test]
fn set_writes_every_place_and_the_tree_then_passes() -> Result<(), std::io::Error> {
    let mut files = good();

    files[4].1 = "{\n  \"name\": \"p\",\n  \"version\": \"1.0.0\",\n  \"x\": 1\n}\n";

    let root = tree("set", files)?;

    assert_eq!(
        xtask(&[
            "version-set",
            "2.1.0",
            "--root",
            &root.display().to_string()
        ])?
        .0,
        0
    );
    assert_eq!(check(&root)?, (0, "version: ok (2.1.0)\n".to_owned()));
    assert_eq!(
        std::fs::read_to_string(root.join("Cargo.lock"))?,
        LOCK.replacen("2.0.0", "2.1.0", 1)
    );
    assert_eq!(
        std::fs::read_to_string(root.join("plugin/.claude-plugin/plugin.json"))?,
        "{\n  \"name\": \"p\",\n  \"version\": \"2.1.0\",\n  \"x\": 1\n}\n"
    );

    Ok(())
}

#[rstest]
#[case::nightly("2026.12.1-nightly.20261226")]
#[case::dev("0.1.0-dev")]
fn set_takes_a_prerelease(#[case] version: &str) -> Result<(), std::io::Error> {
    let root = tree(&format!("set-pre-{version}"), good())?;
    let dir = root.display().to_string();

    assert_eq!(xtask(&["version-set", version, "--root", &dir])?.0, 0);
    assert_eq!(check(&root)?, (0, format!("version: ok ({version})\n")));

    Ok(())
}

#[rstest]
#[case("2.1")]
#[case("v2.1.0")]
#[case("2.1.x")]
#[case("2.1.0-")]
#[case("2.1.0-a..b")]
#[case("2.1.0-a b")]
#[case("2.1.0-01")]
#[case("2.01.0")]
fn set_refuses_a_malformed_version(#[case] version: &str) -> Result<(), std::io::Error> {
    let root = tree(&format!("set-bad-{version}"), good())?;

    assert_eq!(
        xtask(&[
            "version-set",
            version,
            "--root",
            &root.display().to_string()
        ])?
        .0,
        2
    );
    assert_eq!(std::fs::read_to_string(root.join("Cargo.toml"))?, ROOT);

    Ok(())
}

/// The script stands in for a built binary; the name of `dir` stands for the store path's.
#[rstest]
#[case::right("ob-2.0.0", "overbridge 2.0.0", 0, "version: ok (2.0.0)\n")]
#[case::wrong(
    "ob-2.0.0",
    "overbridge 0.0.0",
    1,
    "@bin: reports \"0.0.0\", the source is 2.0.0\n"
)]
#[case::placeholder_path(
    "ob-gui-0.0.0",
    "ob-gui 2.0.0",
    1,
    "@bin: the store path names 0.0.0\n"
)]
fn a_binary_reports_the_source_version(
    #[case] dir: &str,
    #[case] output: &str,
    #[case] code: i32,
    #[case] want: &str,
) -> Result<(), std::io::Error> {
    let bin_dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("version-bin")
        .join(dir)
        .join(code.to_string());

    std::fs::create_dir_all(&bin_dir)?;

    let bin = bin_dir.join("tool");

    std::fs::write(&bin, format!("#!/bin/sh\nprintf '{output}\\n'\n"))?;
    std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;

    let root = tree(&format!("bin-{dir}-{code}"), good())?;
    let bin = bin.display().to_string();
    let got = xtask(&["version-check", "--root", &root.display().to_string(), &bin])?;

    assert_eq!(got, (code, want.replace("@bin", &bin)));

    Ok(())
}

#[test]
fn this_repository_has_one_version() -> Result<(), std::io::Error> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let (code, out) = check(&root)?;

    assert_eq!((code, out.starts_with("version: ok (")), (0, true), "{out}");

    Ok(())
}
