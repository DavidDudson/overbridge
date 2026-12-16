//! Each rule has an ok fixture that passes and a bad fixture that fails with `path:line rule-id message`.
//! The expected text is written out literally.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use xtask::config::{ArchConfig, ExpectBudget};
use xtask::rules::layers::{self, CrateInfo};
use xtask::rules::{budget, constructors, manifest, primitives, shape};
use xtask::source::SourceFile;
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

fn source(rel: &str) -> Result<SourceFile, String> {
    SourceFile::parse(rel, &text(rel)?).map_err(|violation| violation.to_string())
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
    let none = BTreeMap::new();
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
        show(shape::trait_size(&ok, "demo", &none)),
        Vec::<String>::new(),
        "trait-size ok"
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
    assert_eq!(
        show(shape::trait_size(&bad, "demo", &none)),
        ["bad/shape.rs:24 trait-size Big has 6 required methods, at most 5; split it"],
        "trait-size bad"
    );
    let ceiling = BTreeMap::from([("demo::Big".to_owned(), 6)]);
    assert_eq!(
        show(shape::trait_size(&bad, "demo", &ceiling)),
        Vec::<String>::new(),
        "a ceiling admits an existing trait"
    );
    Ok(())
}

#[test]
fn expect_budget() -> Result<(), String> {
    let file = source("ok/expects.rs")?;
    assert_eq!(budget::count(&file), 3, "two #[expect] plus one arch-allow");
    let budgets = |count: usize| ExpectBudget {
        budget: BTreeMap::from([("demo".to_owned(), count)]),
    };
    assert_eq!(
        budget::check("demo", "demo/Cargo.toml", 3, &budgets(3)),
        None,
        "at budget passes"
    );
    assert_eq!(
        budget::check("demo", "demo/Cargo.toml", 1, &budgets(3)),
        None,
        "under budget passes"
    );
    assert_eq!(
        budget::check("demo", "demo/Cargo.toml", 4, &budgets(3))
            .map(|violation| violation.to_string())
            .as_deref(),
        Some(
            "demo/Cargo.toml:1 expect-budget demo has 4 #[expect] or arch-allow escapes, budget 3; remove one, or raise the budget in arch/expect-budget.toml in this diff"
        ),
        "over budget"
    );
    assert_eq!(
        budget::check("other", "other/Cargo.toml", 1, &budgets(3))
            .map(|violation| violation.to_string())
            .as_deref(),
        Some(
            "other/Cargo.toml:1 expect-budget other has 1 #[expect] or arch-allow escapes, budget 0; remove one, or raise the budget in arch/expect-budget.toml in this diff"
        ),
        "an unlisted crate has none"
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
    let config = ArchConfig::parse("arch.toml", &text(&format!("{dir}/layers/arch.toml"))?)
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
fn syntax_errors_are_reported_not_skipped() {
    assert_eq!(
        SourceFile::parse("x.rs", "fn 1() {}")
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
