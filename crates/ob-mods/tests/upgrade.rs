#![expect(clippy::unwrap_used, reason = "a test fails by panicking")]
#![expect(clippy::indexing_slicing, reason = "a test fails by panicking")]

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};

use ob_mods::{Ctx, Io, Run, Runner, run};
use pretty_assertions::assert_eq;
use rstest::rstest;

/// sha256 of `archive bytes`.
const SUM: &str =
    "cc9c340301ad4ba5e54aa24b442ff938d1ed84f7f32c4c5a73773c58af37bd1b  overbridge.tar.gz\n";

/// Fakes `curl`, `tar`, `brew`, `claude` and the installed CLI: the process boundary.
struct Fake {
    sum: &'static str,
    fail: &'static str,
    prefix: PathBuf,
    ran: RefCell<Vec<String>>,
}

fn put(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// An archive folder's contents, each file holding `text`.
fn lay_out(dir: &Path, text: &str) {
    for part in [
        "ob",
        "obd",
        "ob-hook",
        "ob-gui",
        "Overbridge.app/Contents/Info.plist",
        "share/overbridge/mods/.keep",
    ] {
        put(&dir.join(part), text);
    }
    put(
        &dir.join("share/overbridge/.claude-plugin/marketplace.json"),
        r#"{"name":"ob","plugins":[]}"#,
    );
}

impl Runner for Fake {
    fn run(&self, cmd: &[String], _cwd: Option<&Path>) -> Run {
        let joined = cmd.join(" ");
        let mut stdout = String::new();

        match (cmd[0].as_str(), cmd.get(2).map(String::as_str)) {
            ("curl", Some("-o")) => {
                let text = if joined.ends_with(".sha256") {
                    self.sum
                } else {
                    "archive bytes"
                };
                put(Path::new(&cmd[3]), text);
            }
            ("curl", _) => r#"{"tag_name":"v2.0.0"}"#.clone_into(&mut stdout),
            ("tar", _) => {
                let archive = Path::new(&cmd[2]);
                let name = archive.file_name().unwrap().to_str().unwrap();
                let into = Path::new(&cmd[4]).join(name.strip_suffix(".tar.gz").unwrap());
                lay_out(&into, "new");
                if name.contains("-v0.") {
                    fs::remove_file(into.join("ob-gui")).unwrap();
                    fs::remove_dir_all(into.join("Overbridge.app")).unwrap();
                }
            }
            ("brew", _) if joined.contains("--versions") => {
                "overbridge 2.0.0\n".clone_into(&mut stdout);
            }
            ("brew", _) if joined.contains("--prefix") => {
                stdout = format!("{}\n", self.prefix.display());
            }
            _ => {}
        }
        self.ran.borrow_mut().push(joined.clone());

        Run {
            ok: self.fail.is_empty() || !joined.ends_with(self.fail),
            stdout,
            stderr: String::new(),
        }
    }
}

struct Seen {
    code: i32,
    said: String,
    ran: Vec<String>,
}

struct Case {
    base: tempfile::TempDir,
    exe: &'static str,
    agent: bool,
    sum: &'static str,
    fail: &'static str,
    version: &'static str,
}

impl Case {
    fn new(exe: &'static str) -> Self {
        let base = tempfile::tempdir().unwrap();

        lay_out(&base.path().join("app"), "old");
        put(
            &base.path().join("root/config.yml"),
            "bundled-mods: false\n",
        );

        Self {
            base,
            exe,
            agent: false,
            sum: SUM,
            fail: "",
            version: "1.0.0",
        }
    }

    fn at(&self, rel: &str) -> PathBuf {
        fs::canonicalize(self.base.path()).unwrap().join(rel)
    }

    fn upgrade(&self, args: &[&str]) -> Seen {
        let base = self.at("");
        let fake = Fake {
            sum: self.sum,
            fail: self.fail,
            prefix: self.at("opt"),
            ran: RefCell::new(Vec::new()),
        };
        let exe = if self.exe.starts_with('/') {
            PathBuf::from(self.exe)
        } else {
            base.join(self.exe)
        };
        let ctx = Ctx {
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
            root: base.join("root"),
            home: base.join("home"),
            claude_config: None,
            package: None,
            under_claude: self.agent,
            exe,
            version: self.version.to_owned(),
            now_ms: 0,
        };
        let said = RefCell::new(String::new());
        let line = |text: &str| said.borrow_mut().extend([text, "\n"]);
        let words: Vec<String> = std::iter::once("upgrade")
            .chain(args.iter().copied())
            .map(str::to_owned)
            .collect();
        let code = run(
            &ctx,
            &fake,
            &Io {
                out: &line,
                err: &line,
            },
            &words,
        );
        let text = base.to_string_lossy();

        Seen {
            code,
            said: said.borrow().replace(&*text, "<base>/"),
            ran: fake
                .ran
                .take()
                .iter()
                .map(|cmd| cmd.replace(&*text, "<base>/").replace("//", "/"))
                .collect(),
        }
    }

    fn parts(&self) -> [String; 4] {
        ["ob", "obd", "ob-hook", "share/overbridge/mods/.keep"]
            .map(|part| fs::read_to_string(self.at("app").join(part)).unwrap())
    }
}

/// The installed CLI's commands, in order.
fn cli_runs(seen: &Seen, cli: &str) -> Vec<String> {
    seen.ran
        .iter()
        .filter_map(|cmd| cmd.strip_prefix(cli))
        .map(|rest| rest.trim().replace("<base>/root/config.yml", "CONFIG"))
        .collect()
}

#[test]
fn an_archive_install_is_replaced_and_the_new_binary_migrates() {
    let case = Case::new("app/ob");

    let seen = case.upgrade(&[]);

    assert_eq!(seen.code, 0, "{}", seen.said);
    assert_eq!(case.parts(), ["new", "new", "new", "new"]);
    assert_eq!(
        cli_runs(&seen, "<base>/app/ob "),
        ["migrate", "mods ls", "config check CONFIG"]
    );
    assert_eq!(fs::read_to_string(case.at("app/ob-gui")).unwrap(), "new");
    let plist = case.at("app/Overbridge.app/Contents/Info.plist");
    assert_eq!(fs::read_to_string(plist).unwrap(), "new");
    assert_eq!(fs::read_dir(case.at("app")).unwrap().count(), 6);
}

#[test]
fn an_install_without_the_window_gets_it_at_the_same_version() {
    let case = Case {
        version: "2.0.0",
        ..Case::new("app/ob")
    };
    fs::remove_file(case.at("app/ob-gui")).unwrap();

    let seen = case.upgrade(&[]);

    assert_eq!(seen.code, 0, "{}", seen.said);
    assert_eq!(fs::read_to_string(case.at("app/ob-gui")).unwrap(), "new");
}

#[test]
fn a_downgrade_to_a_release_without_the_window_removes_it() {
    let case = Case::new("app/ob");

    let seen = case.upgrade(&["0.9.0"]);

    assert_eq!(seen.code, 0, "{}", seen.said);
    assert!(!case.at("app/ob-gui").exists(), "{}", seen.said);
    assert!(!case.at("app/Overbridge.app").exists(), "{}", seen.said);
    assert_eq!(case.parts(), ["new", "new", "new", "new"]);
}

#[test]
fn a_wrong_checksum_installs_nothing() {
    let case = Case {
        sum: "0000  overbridge.tar.gz\n",
        ..Case::new("app/ob")
    };

    let seen = case.upgrade(&[]);

    assert_eq!(seen.code, 1);
    assert!(seen.said.contains("published sha256"), "{}", seen.said);
    assert_eq!(case.parts(), ["old", "old", "old", "old"]);
    assert_eq!(fs::read_dir(case.at("app")).unwrap().count(), 6);
}

#[test]
fn under_an_agent_migrations_are_only_listed() {
    let case = Case {
        agent: true,
        ..Case::new("app/ob")
    };

    let seen = case.upgrade(&[]);

    assert_eq!(
        cli_runs(&seen, "<base>/app/ob "),
        ["migrate --dry-run", "mods ls", "config check CONFIG"]
    );
}

#[test]
fn a_failed_migration_fails_the_upgrade() {
    let case = Case {
        fail: " migrate",
        ..Case::new("app/ob")
    };

    assert_eq!(case.upgrade(&[]).code, 1);
}

#[test]
fn a_downgrade_runs_no_migration() {
    let case = Case::new("app/ob");

    let seen = case.upgrade(&["0.9.0"]);

    assert_eq!(
        cli_runs(&seen, "<base>/app/ob "),
        ["mods ls", "config check CONFIG"]
    );
}

#[test]
fn homebrew_upgrades_and_runs_the_linked_binary() {
    let case = Case::new("Cellar/overbridge/1.0.0/libexec/ob");

    lay_out(&case.at("opt/libexec"), "new");
    let seen = case.upgrade(&[]);

    assert_eq!(seen.code, 0, "{}", seen.said);
    assert_eq!(seen.ran[0], "brew upgrade overbridge");
    assert_eq!(
        cli_runs(&seen, "<base>/opt/bin/overbridge "),
        ["migrate", "mods ls", "config check CONFIG"]
    );
}

#[test]
fn a_homebrew_head_install_fetches_head() {
    let case = Case::new("Cellar/overbridge/HEAD-abc1234/libexec/ob");

    lay_out(&case.at("opt/libexec"), "new");
    let seen = case.upgrade(&[]);

    assert_eq!(seen.ran[0], "brew upgrade --fetch-HEAD overbridge");
}

#[rstest]
#[case::nix("/nix/store/abc-overbridge/bin/ob", &[], "nix profile upgrade overbridge")]
#[case::npm("lib/node_modules/overbridge/ob", &[], "no longer published to npm")]
#[case::source_build("target/release/ob", &[], "was not installed from a release")]
#[case::homebrew_version("Cellar/overbridge/1.0.0/libexec/ob", &["2.0.0"], "only the latest")]
#[case::bad_version("app/ob", &["nope"], "'nope' is not a version")]
fn refusals_run_nothing(#[case] exe: &'static str, #[case] args: &[&str], #[case] want: &str) {
    let seen = Case::new(exe).upgrade(args);

    assert_eq!((seen.code, seen.ran.len()), (1, 0));
    assert!(seen.said.contains(want), "{}", seen.said);
}

#[test]
fn a_plugin_failure_still_migrates() {
    let case = Case {
        fail: "plugin marketplace list --json",
        ..Case::new("app/ob")
    };

    let seen = case.upgrade(&[]);

    assert_eq!(seen.code, 1);
    assert_eq!(
        cli_runs(&seen, "<base>/app/ob "),
        ["migrate", "mods ls", "config check CONFIG"]
    );
}

#[test]
fn an_older_latest_release_is_not_installed_unasked() {
    let case = Case {
        version: "3.0.0",
        ..Case::new("app/ob")
    };

    let seen = case.upgrade(&[]);

    assert_eq!(seen.code, 0, "{}", seen.said);
    assert_eq!(case.parts(), ["old", "old", "old", "old"]);
}
