use std::cell::Cell;

use pretty_assertions::assert_eq;
use rstest::rstest;

use super::*;

/// Git as a script: the diff and numstat it prints, and what it says of the default branch.
struct Fake {
    diff: Option<&'static str>,
    numstat: &'static str,
}

impl DiffGit for Fake {
    fn trimmed(&self, _dir: &Path, args: &[&str]) -> Option<String> {
        match args.first().copied() {
            Some("symbolic-ref") => Some("main".to_owned()),
            Some("merge-base") => Some("abc123".to_owned()),
            _ => None,
        }
    }

    fn raw(&self, _dir: &Path, args: &[String], _limit: Duration) -> Option<String> {
        if args.iter().any(|arg| arg == "--numstat") {
            return Some(self.numstat.to_owned());
        }
        self.diff.map(str::to_owned)
    }

    fn tree(&self, _dir: &Path) -> Option<String> {
        Some("c".repeat(40))
    }
}

const DIFF: &str = include_str!("../../tests/golden/diff-show-input.txt");

fn world(state: &str) -> (tempfile::TempDir, Env) {
    let dir = tempfile::tempdir().expect("tempdir");
    let meta = dir.path().join(".overbridge");

    std::fs::create_dir_all(&meta).expect("meta");
    std::fs::write(meta.join("state.json"), state).expect("state");
    std::fs::write(
        dir.path().join("repos.toml"),
        "[repos.app]\ndefault_branch = \"main\"\n",
    )
    .expect("repos");
    let env = Env {
        root: dir.path().to_path_buf(),
        cwd: dir.path().join("w/app"),
        name: Some("w".to_owned()),
    };

    (dir, env)
}

const ONE: &str = r#"{"version":1,"workspaces":{"w":{"repos":{"app":{"branch":"b"}}}}}"#;

/// The overlay, opened or refused.
struct Overlays(Cell<u32>, Result<(), Failure>);

impl Overlay for Overlays {
    fn show(&self, env: &Env, ws: &str) -> Result<(), Failure> {
        self.open(env, ws)
    }

    fn open(&self, _env: &Env, _ws: &str) -> Result<(), Failure> {
        self.0.set(self.0.get().saturating_add(1));

        self.1.clone()
    }
}

fn shown(env: &Env, git: &dyn DiffGit, args: &[&str]) -> (Exit, String) {
    over(env, git, &Overlays(Cell::new(0), Ok(())), args).0
}

/// Run with this overlay: the exit and what went to stdout, and what went to stderr.
fn over(
    env: &Env,
    git: &dyn DiffGit,
    overlay: &Overlays,
    args: &[&str],
) -> ((Exit, String), String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut io = Io {
        now_ms: 0,
        out: &mut out,
        err: &mut err,
    };
    let exit = run(env, git, overlay, args, &mut io);

    (
        (exit, String::from_utf8(out).expect("utf8")),
        String::from_utf8(err).expect("utf8"),
    )
}

/// Git that cannot read the focused diff but draws the plain one.
struct Flaky;

impl DiffGit for Flaky {
    fn trimmed(&self, _dir: &Path, _args: &[&str]) -> Option<String> {
        None
    }

    fn raw(&self, _dir: &Path, args: &[String], _limit: Duration) -> Option<String> {
        args.iter()
            .any(|arg| arg == "--color=always")
            .then(|| "PLAIN\n".to_owned())
    }

    fn tree(&self, _dir: &Path) -> Option<String> {
        None
    }
}

#[test]
fn the_branch_diff_is_what_typescript_prints() {
    let (_d, env) = world(ONE);
    let git = Fake {
        diff: Some(DIFF),
        numstat: "2\t1\tsrc/a.ts\n1\t1\tREADME.md\n",
    };

    assert_eq!(
        shown(&env, &git, &[]),
        (
            Exit::Code(0),
            include_str!("../../tests/golden/diff-show-branch.txt").to_owned()
        )
    );
}

#[test]
fn stats_print_the_counts_with_no_header() {
    let (_d, env) = world(ONE);
    let git = Fake {
        diff: Some(DIFF),
        numstat: "",
    };

    assert_eq!(
        shown(&env, &git, &["--stats"]),
        (
            Exit::Code(0),
            include_str!("../../tests/golden/diff-show-stats.txt").to_owned()
        )
    );
}

#[rstest]
#[case(false, "no changes\n")]
#[case(true, "no turn recorded yet. Send a prompt first\n")]
fn an_empty_diff_says_why(#[case] turn: bool, #[case] want: &str) {
    let (_d, env) = world(ONE);
    let git = Fake {
        diff: Some(""),
        numstat: "",
    };

    assert_eq!(
        shown(&env, &git, if turn { &["--turn"] } else { &[] }),
        (Exit::Code(0), want.to_owned())
    );
}

#[test]
fn a_turn_with_no_changes_says_so() {
    let (_d, env) = world(ONE);
    let tree = "a".repeat(40);

    std::fs::create_dir_all(env.meta().join("turn")).expect("turn");
    std::fs::write(
        env.meta().join("turn/w.json"),
        format!(r#"{{"at":1,"trees":{{"app":"{tree}"}}}}"#),
    )
    .expect("snapshot");
    let git = Fake {
        diff: Some(""),
        numstat: "",
    };

    assert_eq!(
        shown(&env, &git, &["--turn"]),
        (Exit::Code(0), "no changes in the last turn\n".to_owned())
    );
}

#[test]
fn the_full_mode_draws_every_change_under_a_header_per_file() {
    let (_d, env) = world(ONE);
    let git = Fake {
        diff: Some(DIFF),
        numstat: "2\t1\tsrc/a.ts\n1\t1\tREADME.md\n",
    };
    let plain = |text: &str| {
        let mut parts = text.split('\u{1b}');
        let head = parts.next().unwrap_or_default().to_owned();

        parts.fold(head, |out, part| {
            out + part.split_once('m').map_or("", |(_, rest)| rest)
        })
    };
    let (_, inline) = shown(&env, &git, &["--full"]);

    assert_eq!(
        plain(&inline),
        "branch \u{b7} full \u{b7} 2 files +3 \u{2212}2  (t: turn/branch, v: focused/full, c: relaxed)\n\
         \u{2500}\u{2500} src/a.ts (modified) +2 \u{2212}1\n\
         @@ -1,7 +1,8 @@\n \
         import { x } from \"./x\";\n\
         +import { y } from \"./y\";\n \n \
         export function f() {\n\
         -  return x;\n\
         +  return x + y;\n \
         }\n \n \
         export const z = 1;\n\
         \u{2500}\u{2500} README.md (modified) +1 \u{2212}1\n\
         @@ -1,2 +1,2 @@\n\
         -old title\n\
         +new title\n \
         text\n\n"
    );

    let (_, split) = shown(&env, &git, &["--side-by-side"]);
    let title = plain(&split)
        .lines()
        .find(|line| line.starts_with("old title"))
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "));

    assert_eq!(title.as_deref(), Some("old title \u{2502} new title"));
}

#[test]
fn a_git_that_fails_in_the_focused_mode_shows_the_plain_diff() {
    let (_d, env) = world(ONE);

    assert_eq!(
        shown(&env, &Flaky, &[]),
        (
            Exit::Code(0),
            "\u{1b}[1mbranch \u{b7} focused\u{1b}[0m \u{b7} 0 files \u{1b}[32m+0\u{1b}[0m \u{1b}[31m\u{2212}0\u{1b}[0m\u{1b}[2m  (t: turn/branch, v: focused/full, c: relaxed)\u{1b}[0m\nPLAIN\n\n\n"
                .to_owned()
        )
    );
}

#[rstest]
#[case(&["--keep", "nonsense"], "--keep: unknown noise \"nonsense\". Use format, imports, moved, comments, generated, renamed, mode, tests, repeated, docs, identifiers, threaded, modifiers, mirrors")]
#[case(&["--keep"], "Option '--keep <value>' argument missing")]
#[case(&["--turn=1"], "Option '--turn' does not take an argument")]
#[case(&["--bogus"], "Unknown option '--bogus'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--bogus\"")]
#[case(&["--ws", "x"], "no workspace 'x'")]
#[case(&["--focused", "--full"], "--focused conflicts with --full and --side-by-side")]
#[case(&["--focused", "--side-by-side"], "--focused conflicts with --full and --side-by-side")]
#[case(&["--full", "--keep", "format"], "--keep needs the focused mode (drop --full)")]
#[case(&["--full", "--hide-imports"], "--hide-imports needs the focused mode (drop --full)")]
#[case(&["--side-by-side", "--stats"], "--stats needs the focused mode (drop --full)")]
#[case(&["--toggle", "nope"], "--toggle: use scope, mode or context")]
#[case(&["--toggle"], "Option '--toggle <value>' argument missing")]
fn a_bad_command_line_is_refused_in_typescripts_words(#[case] args: &[&str], #[case] want: &str) {
    let (_d, env) = world(ONE);
    let git = Fake {
        diff: Some(DIFF),
        numstat: "",
    };

    assert_eq!(
        over(&env, &git, &Overlays(Cell::new(0), Ok(())), args),
        (
            (Exit::Code(1), String::new()),
            format!("overbridge: {want}\n")
        )
    );
}

#[test]
fn a_toggle_flips_the_saved_view_wherever_it_stands_and_shows_nothing() {
    let (_d, env) = world(ONE);
    let git = Fake {
        diff: Some(DIFF),
        numstat: "",
    };

    assert_eq!(
        shown(&env, &git, &["--turn", "--toggle", "mode"]),
        (Exit::Code(0), String::new())
    );
    assert_eq!(
        std::fs::read_to_string(env.meta().join("diff-view/w.json")).unwrap_or_default(),
        r#"{"scope":"branch","mode":"full","relaxed":false}"#
    );
}

#[rstest]
#[case(Ok(()), (Exit::Code(0), ""))]
#[case(Err("could not open the diff viewer".into()), (Exit::Code(1), "overbridge: could not open the diff viewer\n"))]
fn the_overlay_opens_instead_of_printing(
    #[case] answer: Result<(), Failure>,
    #[case] want: (Exit, &str),
) {
    let (_d, env) = world(ONE);
    let overlay = Overlays(Cell::new(0), answer);
    let ((exit, out), err) = over(&env, &Flaky, &overlay, &["--overlay"]);

    assert_eq!((exit, out, err), (want.0, String::new(), want.1.to_owned()));
    assert_eq!(overlay.0.get(), 1);
}

#[test]
fn repos_list_in_object_key_order() {
    let names = ["b", "10", "a", "2", "02", "4294967295"];

    assert_eq!(
        js_key_order(names.map(str::to_owned).to_vec()),
        ["2", "10", "b", "a", "02", "4294967295"]
            .map(str::to_owned)
            .to_vec()
    );
}

#[test]
fn two_repos_each_get_a_header_and_the_totals_are_per_repo() {
    let (_d, env) = world(
        r#"{"version":1,"workspaces":{"w":{"repos":{"app":{"branch":"b"},"lib":{"branch":"b"}}}}}"#,
    );
    let git = Fake {
        diff: Some(DIFF),
        numstat: "2\t1\tsrc/a.ts\n1\t1\tREADME.md\n",
    };
    let (exit, out) = shown(&env, &git, &[]);

    assert_eq!(exit, Exit::Code(0));
    assert_eq!(
        out.matches("\u{1b}[1mapp \u{b7} branch").count()
            + out.matches("\u{1b}[1mlib \u{b7} branch").count(),
        2
    );
}

#[rstest]
#[case("", 0, 0, 0)]
#[case("3\t1\ta\n-\t-\tb.png\nnot a row\n", 2, 3, 1)]
fn numstat_totals_skip_binary_counts(
    #[case] text: &str,
    #[case] files: u64,
    #[case] added: u64,
    #[case] deleted: u64,
) {
    let stat = Numstat::parse(text);

    assert_eq!(
        (stat.files, stat.added, stat.deleted),
        (files, added, deleted)
    );
}
