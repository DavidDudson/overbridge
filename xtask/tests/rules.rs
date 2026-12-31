//! Each rule has a passing ok fixture and a failing bad one; the expected text is written out literally.

use std::fs;
use std::path::{Path, PathBuf};

use xtask::config::Arch;
use xtask::rules::layers::{self, CrateInfo};
use xtask::rules::{constructors, manifest, primitives, providers, shape, spawns};
use xtask::source;
use xtask::workspace::parse_metadata;
use xtask::{Violation, run_arch};

fn fixture(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(rel)
}

fn text(rel: &str) -> Result<String, String> {
    fs::read_to_string(fixture(rel)).map_err(|err| format!("{rel}: {err}"))
}

fn source(rel: &str) -> Result<source::File, String> {
    source::File::parse(rel, &text(rel)?).map_err(|violation| violation.to_string())
}

fn show(found: impl IntoIterator<Item = Violation>) -> Vec<String> {
    found
        .into_iter()
        .map(|violation| violation.to_string())
        .collect()
}

#[test]
fn bare_primitive() -> Result<(), String> {
    assert_eq!(
        show(primitives::check(&source("ok/bare_primitive.rs")?)),
        Vec::<String>::new(),
        "ok fixture"
    );
    assert_eq!(
        show(primitives::check(&source("bad/bare_primitive.rs")?)),
        [
            "bad/bare_primitive.rs:1 bare-primitive size: bare u64, String in a public signature; use a newtype from ob-units or ob-ids",
            "bad/bare_primitive.rs:8 bare-primitive name: bare &str in a public signature; use a newtype from ob-units or ob-ids",
            "bad/bare_primitive.rs:14 bare-primitive poll: bare Duration, usize in a public signature; use a newtype from ob-units or ob-ids",
        ],
        "bad fixture"
    );
    Ok(())
}

#[test]
fn fallible_new_and_conversion_fn() -> Result<(), String> {
    assert_eq!(
        show(constructors::check(&[source("ok/constructors.rs")?])),
        Vec::<String>::new(),
        "ok fixture"
    );
    assert_eq!(
        show(constructors::check(&[source("bad/constructors.rs")?])),
        [
            "bad/constructors.rs:6 fallible-new Port has TryFrom or FromStr, so it has no `pub fn new`; build it by parsing",
            "bad/constructors.rs:18 conversion-fn parse_port: implement FromStr, From, TryFrom, AsRef or Display instead of a free conversion function",
            "bad/constructors.rs:20 conversion-fn to_text: implement FromStr, From, TryFrom, AsRef or Display instead of a free conversion function",
            "bad/constructors.rs:22 conversion-fn from_text: implement FromStr, From, TryFrom, AsRef or Display instead of a free conversion function",
        ],
        "bad fixture"
    );
    Ok(())
}

#[test]
fn shape_rules() -> Result<(), String> {
    let ok = source("ok/shape.rs")?;
    let bad = source("bad/shape.rs")?;
    assert_eq!(
        show(shape::deref_newtype(std::slice::from_ref(&ok))),
        Vec::<String>::new(),
        "deref ok"
    );
    assert_eq!(
        show(shape::mut_self(&ok)),
        Vec::<String>::new(),
        "mut-self ok"
    );
    assert_eq!(
        show(shape::dyn_in_core(&ok)),
        Vec::<String>::new(),
        "dyn ok"
    );

    assert_eq!(
        show(shape::deref_newtype(std::slice::from_ref(&bad))),
        [
            "bad/shape.rs:5 deref-newtype Meters is a newtype; replace Deref with AsRef or a named accessor",
            "bad/shape.rs:12 deref-newtype Meters is a newtype; replace DerefMut with AsRef or a named accessor",
        ],
        "deref bad"
    );
    assert_eq!(
        show(shape::mut_self(&bad)),
        [
            "bad/shape.rs:19 mut-self bump: `&mut self` on a core type; take self and return a new value"
        ],
        "mut-self bad"
    );
    assert_eq!(
        show(shape::dyn_in_core(&bad)),
        ["bad/shape.rs:33 dyn-in-core dyn in a core crate; use a generic parameter"],
        "dyn bad"
    );
    Ok(())
}

#[test]
fn machete_ignores_need_a_comment() -> Result<(), String> {
    assert_eq!(
        show(manifest::machete_comments(
            "ok/Cargo.toml",
            &text("ok/Cargo.machete.toml")?
        )),
        Vec::<String>::new(),
        "ok"
    );
    assert_eq!(
        show(manifest::machete_comments(
            "bad/Cargo.toml",
            &text("bad/Cargo.machete.toml")?
        )),
        [
            "bad/Cargo.toml:7 machete-comment explain why this dependency is ignored with a trailing `# reason` comment"
        ],
        "bad"
    );
    Ok(())
}

#[test]
fn crates_opt_into_workspace_lints() -> Result<(), String> {
    assert_eq!(
        manifest::lints_workspace("ok/Cargo.toml", &text("ok/Cargo.lints.toml")?),
        None,
        "ok"
    );
    assert_eq!(
        manifest::lints_workspace("bad/Cargo.toml", &text("bad/Cargo.lints.toml")?)
            .map(|violation| violation.to_string())
            .as_deref(),
        Some(
            "bad/Cargo.toml:1 lints-workspace add `[lints]` with `workspace = true`; per-crate lint levels are not allowed"
        ),
        "bad"
    );
    Ok(())
}

#[test]
fn core_clippy_matches_the_template() {
    assert_eq!(
        manifest::core_clippy("c/clippy.toml", "a = 1\n", Some("a = 1\n")),
        None,
        "same bytes"
    );
    assert_eq!(
        manifest::core_clippy("c/clippy.toml", "a = 1\n", Some("a = 2\n"))
            .map(|violation| violation.to_string())
            .as_deref(),
        Some(
            "c/clippy.toml:1 core-clippy differs from clippy.core.toml; copy the template over it"
        ),
        "different"
    );
    assert_eq!(
        manifest::core_clippy("c/clippy.toml", "a = 1\n", None)
            .map(|violation| violation.to_string())
            .as_deref(),
        Some(
            "c/clippy.toml:1 core-clippy core crate has no clippy.toml; copy clippy.core.toml here"
        ),
        "missing"
    );
}

fn layer_run(dir: &str, manifests: &[(&str, &str)]) -> Result<Vec<String>, String> {
    let config = Arch::parse("arch.toml", &text(&format!("{dir}/layers/arch.toml"))?)
        .map_err(|err| err.to_string())?;
    let crates: Vec<CrateInfo> = parse_metadata(
        &text(&format!("{dir}/layers/metadata.json"))?,
        Path::new("/r"),
    )
    .map_err(|err| err.to_string())?;
    let texts = manifests
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect();
    Ok(show(layers::check(&crates, &config, &texts)))
}

#[test]
fn layers_point_downward() -> Result<(), String> {
    assert_eq!(
        layer_run("ok", &[])?,
        Vec::<String>::new(),
        "ok: down edge, dev edge and external dep are fine"
    );
    assert_eq!(
        layer_run("bad", &[("a", "[dependencies]\nb.workspace = true\n")])?,
        [
            "a/Cargo.toml:2 layer-edge a (layer 0) depends on b (layer 0); edges go to lower layers only",
            "c/Cargo.toml:1 layer-unmapped c is not in arch/arch.toml [layers]",
            "arch/arch.toml:1 layer-stale z is in [layers] but not in the workspace",
            "arch/arch.toml:1 layer-unnamed layer 3 has no name in [layer-names]; say what it is for",
        ],
        "bad"
    );
    Ok(())
}

#[test]
fn only_a_root_or_a_provider_depends_on_a_provider() -> Result<(), String> {
    let config = Arch::parse(
        "arch.toml",
        "[layers]\n[core]\ncrates = []\n[providers]\nroots = [\"ob\"]\n",
    )
    .map_err(|err| err.to_string())?;
    let run = |dir: &str| -> Result<Vec<String>, String> {
        let crates = parse_metadata(
            &text(&format!("{dir}/providers/metadata.json"))?,
            Path::new("/r"),
        )
        .map_err(|err| err.to_string())?;
        let manifests = [(
            "ob-check".to_owned(),
            "[dependencies]\nob-provider-nx.workspace = true\n".to_owned(),
        )]
        .into();

        Ok(show(providers::deps(&crates, &config, &manifests)))
    };

    assert_eq!(run("ok")?, Vec::<String>::new(), "ok fixture");
    assert_eq!(
        run("bad")?,
        [
            "c/Cargo.toml:2 provider-dep ob-check depends on ob-provider-nx; read the provider registry instead"
        ],
        "bad fixture"
    );
    Ok(())
}

#[test]
fn the_provider_name_count_only_goes_down() -> Result<(), String> {
    let run = |file: &str, github: usize, nx: usize| -> Result<Vec<String>, String> {
        let config = Arch::parse(
            "arch.toml",
            &format!("[layers]\n[core]\ncrates = []\n[provider-names]\ncargo = 1\ngithub = {github}\nnx = {nx}\n"),
        )
        .map_err(|err| err.to_string())?;

        Ok(show(providers::ratchet(&[&source(file)?], &config)))
    };

    assert_eq!(
        run("bad/provider_names.rs", 3, 3)?,
        Vec::<String>::new(),
        "as recorded"
    );
    assert_eq!(
        run("bad/provider_names.rs", 2, 4)?,
        [
            "arch/arch.toml:1 provider-ratchet engine sources name `github` 3 times, above 2; move the provider code into an ob-provider-* crate",
            "arch/arch.toml:1 provider-ratchet engine sources name `nx` 3 times, below 4; lower [provider-names] nx to 3",
        ],
        "moved"
    );
    assert_eq!(
        run("ok/provider_names.rs", 0, 0)?,
        [
            "arch/arch.toml:1 provider-ratchet engine sources name `cargo` 0 times, below 1; lower [provider-names] cargo to 0"
        ],
        "non-mentions"
    );
    Ok(())
}

#[test]
fn git_spawn() -> Result<(), String> {
    assert_eq!(
        show(spawns::check(&[source("ok/git_spawn.rs")?])),
        Vec::<String>::new(),
        "ok fixture"
    );
    assert_eq!(
        show(spawns::check(&[source("bad/git_spawn.rs")?])),
        [
            "bad/git_spawn.rs:2 git-spawn `git` spawned directly; use `ob_git::run_git` or `GitCall`, which limit and count it"
        ],
        "bad fixture"
    );
    Ok(())
}

#[test]
fn a_test_module_file_may_spawn_git() -> Result<(), String> {
    let parse = |path: &str, text: &str| {
        source::File::parse(path, text).map_err(|violation| violation.to_string())
    };
    let files = [
        parse("src/item.rs", "#[cfg(test)]\nmod tests;\n")?,
        parse(
            "src/item/tests.rs",
            "fn repo() { Command::new(\"git\"); }\n",
        )?,
    ];

    assert_eq!(show(spawns::check(&files)), Vec::<String>::new());
    Ok(())
}

#[test]
fn syntax_errors_are_reported_not_skipped() {
    assert_eq!(
        source::File::parse("x.rs", "fn 1() {}")
            .err()
            .map(|violation| violation.to_string())
            .as_deref(),
        Some("x.rs:1 parse-error expected identifier"),
        "parse error"
    );
}

#[test]
fn the_workspace_passes_its_own_rules() -> Result<(), String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("no parent")?;
    assert_eq!(
        show(run_arch(root).map_err(|err| err.to_string())?),
        Vec::<String>::new(),
        "workspace is clean"
    );
    Ok(())
}
