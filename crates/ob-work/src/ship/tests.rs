//! `ship prepare` goldens: `tests/golden/ship/<case>.{world.json,out}` hold the document, replayed through a fake
//! process boundary (git, gh, config, state).

use std::path::PathBuf;

use ob_config::{Approvals, CommitStyle};
use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::Value;

use super::positionals;
use super::prepare::{Lookup, Plain, Run, Said, prepare};

struct World(Value);

impl World {
    fn text(&self, key: &str) -> Option<String> {
        self.0.get(key).and_then(Value::as_str).map(str::to_owned)
    }

    fn flag(&self, key: &str) -> bool {
        self.0.get(key).and_then(Value::as_bool).unwrap_or(false)
    }

    /// The first reply whose key starts the call, else `other`.
    fn reply(&self, list: &str, args: &[&str], other: Said) -> Said {
        let line = args.join(" ");

        self.0
            .get(list)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|row| row[0].as_str().is_some_and(|key| line.starts_with(key)))
            .map_or(other, |row| {
                let said = &row[1];
                let part = |key: &str| said[key].as_str().unwrap_or_default().to_owned();

                Said {
                    ok: said["ok"].as_bool().unwrap_or(false),
                    code: said["code"]
                        .as_i64()
                        .and_then(|code| i32::try_from(code).ok()),
                    stdout: part("stdout"),
                    stderr: part("stderr"),
                }
            })
    }

    fn plain(&self) -> Plain {
        Plain {
            repo: self.text("repo"),
            default_branch: self.text("defaultBranch").unwrap_or_default(),
            review_ship_pr: self.flag("reviewShipPr"),
            approvals: Approvals::from_config(&self.0),
            close_fully: self.0.get("closeFully").and_then(Value::as_bool),
            commit_style: CommitStyle::from_config(&self.0),
            pr_open: self
                .0
                .get("prOpen")
                .and_then(Value::as_str)
                .and_then(ob_config::PrOpen::from_name)
                .unwrap_or_default(),
            watch: self.flag("watch"),
        }
    }
}

impl Run for World {
    fn git(&self, args: &[&str]) -> Said {
        self.reply(
            "git",
            args,
            Said {
                ok: true,
                code: Some(0),
                stdout: String::new(),
                stderr: String::new(),
            },
        )
    }

    fn gh(&self, args: &[&str]) -> Said {
        self.reply(
            "gh",
            args,
            Said {
                ok: false,
                code: Some(1),
                stdout: String::new(),
                stderr: String::new(),
            },
        )
    }

    fn pre_commit(&self, base: &str) -> Option<String> {
        self.text("preCommit")
            .map(|run| run.replace(&["{", "base", "}"].concat(), base))
    }

    fn viewer(&self) -> Option<String> {
        self.text("viewer")
    }
}

impl Lookup for World {
    fn local_review(&self, _repo: Option<&str>, permission: Option<&str>) -> bool {
        ob_config::local_review(None, permission)
    }

    fn claimed_branch(&self, _repo: &str) -> Option<String> {
        self.text("claimed")
    }

    fn stack_of(&self, _branch: &str) -> Option<Vec<String>> {
        self.0.get("stack").and_then(Value::as_array).map(|layers| {
            layers
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
    }

    fn item_from_branch(&self, _branch: &str) -> Option<String> {
        self.text("itemId")
    }

    fn item_title(&self, _id: &str) -> Option<String> {
        self.text("title")
    }

    fn item_link(&self, id: &str) -> String {
        format!("{}{id}", self.text("linkPrefix").unwrap_or_default())
    }
}

fn golden() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/ship")
}

#[test]
fn every_prepare_prints_what_typescript_printed() {
    let mut names: Vec<String> = std::fs::read_dir(golden())
        .unwrap()
        .filter_map(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_str()?
                .strip_suffix(".world.json")
                .map(str::to_owned)
        })
        .collect();

    names.sort();
    assert_eq!(
        names.len(),
        30,
        "a case went missing or was added without its golden"
    );

    for name in names {
        let world: Value = serde_json::from_str(
            &std::fs::read_to_string(golden().join(format!("{name}.world.json"))).unwrap(),
        )
        .unwrap();
        let want = std::fs::read_to_string(golden().join(format!("{name}.out"))).unwrap();

        assert_eq!(
            format!("{}\n", {
                let world = World(world);
                prepare(&world, &world, &world.plain())
            }),
            want,
            "{name}"
        );
    }
}

#[rstest]
#[case(&["prepare"], Some("prepare"))]
#[case(&["--rebase", "prepare"], Some("prepare"))]
#[case(&["prepare", "--", "x"], Some("prepare x"))]
#[case(&[], Some(""))]
#[case(&["nope"], Some("nope"))]
#[case(&["--bogus", "prepare"], None)]
#[case(&["-x"], None)]
#[case(&["--rebase=1"], None)]
fn arguments_parse_as_typescript_reads_them(#[case] args: &[&str], #[case] want: Option<&str>) {
    assert_eq!(
        positionals(args).map(|words| words.join(" ")).as_deref(),
        want
    );
}
