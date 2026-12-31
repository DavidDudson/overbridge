//! Which change blocks matter by syntax alone. A rule here only ever says a block matters: routine is an agent's
//! verdict.

use std::path::Path;

use ob_config_run::diff_settings::Settings;
use ob_diff::{AnalyzedFile, Change, Hunk, LineKind};
use ob_glob::Paths;
use ob_items::{Change as ItemChange, Edit, Item, Kind, Located, Status};
use ob_proto::gui::{Decider, Judged};

use crate::providers::PROVIDERS;

/// Dependency manifests, CI, config schemas and migrations.
const CONTRACT: &[&str] = &[
    "**/{package.json,go.mod,pyproject.toml,Gemfile,pom.xml,build.gradle,build.gradle.kts,flake.nix}",
    "**/requirements*.txt",
    ".circleci/**",
    "**/{Dockerfile,.gitlab-ci.yml}",
    "**/*.schema.json",
    "**/{migrations,migrate}/**",
    "**/*.sql",
];

/// What an added line says to switch a test off.
const SKIPS: &[&str] = &[
    "it.skip(",
    "test.skip(",
    "describe.skip(",
    "concurrent.skip(",
    "unittest.skip",
    "this.skip(",
    "t.skip(",
    "pytest.skip(",
    "it.todo(",
    "test.todo(",
    "xit(",
    "xdescribe(",
    "#[ignore",
    "@pytest.mark.skip",
    "t.Skip(",
];

/// True when `line` holds `skip` as a word of its own, so `exit(` is not `xit(`.
fn skips(line: &str) -> bool {
    let part = |ch: char| ch.is_alphanumeric() || ch == '_';

    SKIPS.iter().any(|skip| {
        line.match_indices(skip).any(|(at, _)| {
            !skip.starts_with(part) || !line.get(..at).is_some_and(|head| head.ends_with(part))
        })
    })
}

fn on(settings: &Settings, rule: &str) -> bool {
    !settings.matters_off.iter().any(|off| off == rule)
}

fn judged(rule: &str, why: impl Into<String>) -> Judged {
    Judged {
        matters: true,
        rule: rule.to_owned(),
        by: Decider::Syntax,
        why: why.into(),
    }
}

/// A path rule that holds for a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hit {
    Instructions,
    /// Holds only for a block that weakens the test.
    Test,
    Contract,
    Listed,
}

/// The path rules of one file, read once for all its blocks, first to apply first.
#[derive(Debug)]
pub(crate) struct FileRules(Vec<Hit>);

impl FileRules {
    pub(crate) fn of(file: &AnalyzedFile, settings: &Settings) -> Self {
        let listed: Vec<Paths> = settings
            .matters_paths
            .iter()
            .map(|glob| Paths::new(&[glob]))
            .collect();
        let contract: Vec<&str> = CONTRACT
            .iter()
            .copied()
            .chain(PROVIDERS.contract_globs())
            .collect();
        let contract = Paths::new(&contract);
        let any = |found: &dyn Fn(&str) -> bool| found(&file.path) || found(&file.old_path);
        let hits = [
            (Hit::Instructions, any(&ob_diff::is_instruction_file)),
            (
                Hit::Test,
                on(settings, "tests-weakened") && any(&ob_diff::is_test_path),
            ),
            (
                Hit::Contract,
                on(settings, "contract") && any(&|path| contract.is_match(path)),
            ),
            (
                Hit::Listed,
                on(settings, "paths") && any(&|path| listed.iter().any(|glob| glob.is_match(path))),
            ),
        ];

        Self(
            hits.into_iter()
                .filter_map(|(hit, holds)| holds.then_some(hit))
                .collect(),
        )
    }

    pub(crate) fn block(&self, change: &Change) -> Option<Judged> {
        let weakened = || {
            change.removed.len() > change.added.len() || change.added.iter().any(|line| skips(line))
        };

        self.0.iter().find_map(|hit| match hit {
            Hit::Instructions => Some(judged("instructions", "agent instruction file")),
            Hit::Test => {
                weakened().then(|| judged("tests-weakened", "test loses lines or gains a skip"))
            }
            Hit::Contract => Some(judged(
                "contract",
                "dependency, CI, schema or migration file",
            )),
            Hit::Listed => Some(judged("paths", "listed in diff.matters.paths")),
        })
    }
}

/// The line numbers of one change block.
#[derive(Debug, Default)]
pub(crate) struct Lines {
    old: Vec<usize>,
    new: Vec<usize>,
}

/// The blocks of `hunk`, one per run of changed lines.
pub(crate) fn blocks_of(hunk: &Hunk) -> Vec<Lines> {
    hunk.lines
        .split(|line| line.kind == LineKind::Context)
        .filter(|run| !run.is_empty())
        .map(|run| {
            let of = |kind| {
                run.iter()
                    .filter(|line| line.kind == kind)
                    .map(|line| line.no)
                    .collect()
            };

            Lines {
                old: of(LineKind::Removed),
                new: of(LineKind::Added),
            }
        })
        .collect()
}

/// What the items of the file say of the block at `lines`.
pub(crate) fn item_rule(
    lines: &Lines,
    changes: &[ItemChange],
    sides: [&str; 2],
    settings: &Settings,
) -> Option<Judged> {
    let added = on(settings, "new-item")
        .then(|| {
            changes.iter().find_map(|change| {
                let item = &change.new.as_ref()?.item;
                let inside = lines.new.iter().any(|line| item.lines.contains(line));

                (change.status == Status::Added && inside)
                    .then(|| judged("new-item", format!("new {} {}", noun(item.kind), item.name)))
            })
        })
        .flatten();

    added.or_else(|| {
        let item = on(settings, "signature")
            .then(|| {
                changes
                    .iter()
                    .find_map(|change| resigned(lines, change, sides))
            })
            .flatten()?;

        Some(judged(
            "signature",
            format!("signature of {} changed", item.name),
        ))
    })
}

/// The item whose signature `change` edited, when the block at `lines` is part of that signature.
fn resigned<'a>(lines: &Lines, change: &'a ItemChange, sides: [&str; 2]) -> Option<&'a Item> {
    if change.edit != Some(Edit::Signature) {
        return None;
    }

    let [old, new] = sides;

    [
        (&change.old, &lines.old, old),
        (&change.new, &lines.new, new),
    ]
    .into_iter()
    .find_map(|(side, changed, path)| {
        let Located { item, .. } = side.as_ref().filter(|side| side.path == path)?;
        // A Python body opens on its first statement, which is not part of the signature.
        let indented = Path::new(path)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("py"));
        let end = item.body.map_or_else(
            || *item.lines.end(),
            |body| {
                if indented && body > item.header {
                    body.saturating_sub(1)
                } else {
                    body
                }
            },
        );
        let header = *item.lines.start()..=end;

        changed
            .iter()
            .any(|line| header.contains(line))
            .then_some(item)
    })
}

const fn noun(kind: Kind) -> &'static str {
    match kind {
        Kind::Function => "function",
        Kind::Method => "method",
        Kind::Struct => "struct",
        Kind::Enum => "enum",
        Kind::Trait => "trait",
        Kind::Impl => "impl",
        Kind::Class => "class",
        Kind::Interface => "interface",
        Kind::TypeAlias => "type",
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;
    use crate::diff_notes::notes_of;

    fn diff_of(path: &str, hunk: &str) -> String {
        format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n{hunk}")
    }

    fn rules_of(diff: &str, settings: &Settings) -> Vec<Option<String>> {
        notes_of(diff, settings)
            .into_iter()
            .flat_map(|notes| notes.files)
            .flat_map(|file| file.hunks)
            .flat_map(|hunk| hunk.blocks)
            .map(|block| block.judged.map(|judged| judged.rule))
            .collect()
    }

    const EDIT: &str = "@@ -1 +1 @@\n-a\n+b\n";
    const DROP: &str = "@@ -1,2 +1 @@\n keep\n-gone\n";

    #[rstest]
    #[case::an_instruction_file("CLAUDE.md", EDIT, Some("instructions"))]
    #[case::a_manifest("app/go.mod", EDIT, Some("contract"))]
    #[case::a_workflow(".circleci/config.yml", EDIT, Some("contract"))]
    #[case::a_test_that_loses_a_line("tests/a.rs", DROP, Some("tests-weakened"))]
    #[case::a_test_that_gains_a_skip(
        "tests/a.rs",
        "@@ -1 +1 @@\n-it(\"x\")\n+it.skip(\"x\")\n",
        Some("tests-weakened")
    )]
    #[case::an_edited_test_line("tests/a.rs", EDIT, None)]
    #[case::a_test_that_calls_exit("tests/a.rs", "@@ -1 +1 @@\n-a\n+exit(1)\n", None)]
    #[case::a_listed_path("src/auth/a.rs", EDIT, Some("paths"))]
    #[case::any_other_change("src/a.rs", EDIT, None)]
    fn a_path_rule_marks_the_block(
        #[case] path: &str,
        #[case] hunk: &str,
        #[case] want: Option<&str>,
    ) {
        let settings = Settings {
            matters_paths: vec!["[".to_owned(), "src/auth/**".to_owned()],
            ..Settings::defaults()
        };

        assert_eq!(
            rules_of(&diff_of(path, hunk), &settings),
            vec![want.map(str::to_owned)]
        );
    }

    #[rstest]
    #[case::the_signature_of_this_file("a.py", 1, true)]
    #[case::the_first_line_of_a_python_body("a.py", 2, false)]
    #[case::a_line_of_the_file_it_moved_from("b.py", 1, false)]
    fn only_a_line_of_this_signature_is_resigned(
        #[case] old: &str,
        #[case] line: usize,
        #[case] want: bool,
    ) {
        let change = ItemChange {
            status: Status::Changed,
            edit: Some(Edit::Signature),
            old: Some(Located {
                path: old.to_owned(),
                item: Item {
                    kind: Kind::Function,
                    name: "f".to_owned(),
                    container: String::new(),
                    lines: 1..=3,
                    header: 1,
                    body: Some(2),
                },
            }),
            new: None,
            guess: false,
        };
        let lines = Lines {
            old: vec![line],
            new: Vec::new(),
        };

        assert_eq!(resigned(&lines, &change, ["a.py", "a.py"]).is_some(), want);
    }

    #[test]
    fn a_rule_switched_off_says_nothing_but_instructions_stay() {
        let settings = Settings {
            matters_off: vec!["contract".to_owned(), "instructions".to_owned()],
            ..Settings::defaults()
        };
        let diff = diff_of("flake.nix", EDIT) + &diff_of("AGENTS.md", EDIT);

        assert_eq!(
            rules_of(&diff, &settings),
            vec![None, Some("instructions".to_owned())]
        );
    }
}
