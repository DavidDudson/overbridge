use std::cell::RefCell;
use std::collections::HashMap;

use pretty_assertions::assert_eq;
use serde_json::{Map, Value};

use super::shell::{
    Deps, EnvVars, Invocation, Spec, cache_key, env_diff, invocation, leading_program, parse_env0,
};
use super::*;

fn argv(words: &[&str]) -> Vec<String> {
    words.iter().map(|writer| (*writer).to_owned()).collect()
}

fn refused(text: &str) -> Parse {
    Parse::Refuse(text.to_owned())
}

fn usage_after(first: &str) -> Parse {
    Parse::Refuse(format!("{first}\n{USAGE}"))
}

#[test]
fn usage_is_the_six_lines_of_the_cli() {
    let lines: Vec<&str> = USAGE.lines().collect();

    assert_eq!(lines.len(), 6);
    assert_eq!(
        lines.first().copied(),
        Some(
            "usage: overbridge check [repo] [--ws name] [--dir path] [--timeout-seconds n] [--force] [--fresh] [--quiet] [--tail n] [--grep re] -- <cmd>..."
        )
    );
    assert_eq!(
        lines.last().copied(),
        Some("       overbridge check [repo] --pre-commit [--base ref] [--force]")
    );
}

#[test]
fn a_plain_check_reads_every_flag() {
    let got = parse(&argv(&[
        "app",
        "--ws",
        "w1",
        "--dir=libs/ui",
        "--timeout-seconds",
        "90",
        "--force",
        "--fresh",
        "--quiet",
        "--tail",
        "20",
        "--grep",
        "err(or)?",
        "--",
        "nx",
        "test",
        "--",
        "-x",
    ]));

    assert_eq!(
        got,
        Parse::Run(Box::new(Parsed {
            repo: Some("app".to_owned()),
            ws: Some("w1".to_owned()),
            dir: Some("libs/ui".to_owned()),
            timeout_seconds: Some(90),
            force: true,
            fresh: true,
            quiet: true,
            tail: Some(20),
            grep: Some("err(or)?".to_owned()),
            command: argv(&["nx", "test", "--", "-x"]),
            mode: CheckRunMode::Single,
        }))
    );
}

#[test]
fn a_bare_command_has_no_repo_and_no_flags() {
    let got = parse(&argv(&["--", "just", "lint"]));

    assert_eq!(
        got,
        Parse::Run(Box::new(Parsed {
            repo: None,
            ws: None,
            dir: None,
            timeout_seconds: None,
            force: false,
            fresh: false,
            quiet: false,
            tail: None,
            grep: None,
            command: argv(&["just", "lint"]),
            mode: CheckRunMode::Single,
        }))
    );
}

#[test]
fn numbers_read_as_javascript_reads_them() {
    let cases = [
        ("2.0", 2),
        ("1e1", 10),
        (" 5 ", 5),
        ("0x10", 16),
        (".5e1", 5),
        ("5.", 5),
        ("0b11", 3),
        ("+3", 3),
        ("7", 7),
    ];

    for (text, want) in cases {
        let got = parse(&argv(&[
            "--tail",
            text,
            "--timeout-seconds",
            text,
            "--",
            "x",
        ]));
        let tail = match got {
            Parse::Run(pred) => (pred.tail, pred.timeout_seconds),
            other @ (Parse::Refuse(_) | Parse::Mode(_)) => {
                panic!("{text}: {other:?}")
            }
        };

        assert_eq!(tail, (Some(want), Some(want)), "{text}");
    }
}

#[test]
fn refusals_carry_the_text_of_the_cli() {
    let cases = [
        (
            vec!["--tail", "0", "--", "x"],
            usage_after("--tail expects a whole number of lines above 0 (got '0')"),
        ),
        (
            vec!["--tail", "abc", "--", "x"],
            usage_after("--tail expects a whole number of lines above 0 (got 'abc')"),
        ),
        (
            vec!["--tail", "", "--", "x"],
            usage_after("--tail expects a whole number of lines above 0 (got '')"),
        ),
        (
            vec!["--tail=-3", "--", "x"],
            usage_after("--tail expects a whole number of lines above 0 (got '-3')"),
        ),
        (
            vec!["--tail", "2.5", "--", "x"],
            usage_after("--tail expects a whole number of lines above 0 (got '2.5')"),
        ),
        (
            vec!["--tail", "Infinity", "--", "x"],
            usage_after("--tail expects a whole number of lines above 0 (got 'Infinity')"),
        ),
        (
            vec!["--tail", "1_0", "--", "x"],
            usage_after("--tail expects a whole number of lines above 0 (got '1_0')"),
        ),
        (
            vec!["--grep", "(", "--", "x"],
            usage_after("--grep expects a regular expression (got '(')"),
        ),
        (
            vec!["--grep", "a(b", "--", "x"],
            usage_after("--grep expects a regular expression (got 'a(b')"),
        ),
        (
            vec!["--grep=[", "--", "x"],
            usage_after("--grep expects a regular expression (got '[')"),
        ),
        (
            vec!["--timeout-seconds", "0", "--", "x"],
            usage_after("--timeout-seconds expects a whole number of seconds above 0 (got '0')"),
        ),
        (
            vec!["--timeout-seconds", "1.5", "--", "x"],
            usage_after("--timeout-seconds expects a whole number of seconds above 0 (got '1.5')"),
        ),
        (
            vec!["--timeout-seconds", "abc", "--", "x"],
            usage_after("--timeout-seconds expects a whole number of seconds above 0 (got 'abc')"),
        ),
    ];

    for (args, want) in cases {
        assert_eq!(parse(&argv(&args)), want, "{args:?}");
    }
}

#[test]
fn a_missing_command_or_a_second_repo_is_the_usage() {
    let cases: [Vec<&str>; 6] = [
        vec![],
        vec!["app"],
        vec!["app", "--"],
        vec!["--force", "--"],
        vec!["a", "b", "--", "x"],
        vec!["--timeout-seconds", "5"],
    ];

    for args in cases {
        assert_eq!(parse(&argv(&args)), refused(USAGE), "{args:?}");
    }
}

#[test]
fn the_first_bad_value_wins_in_the_order_of_the_cli() {
    let all_bad = parse(&argv(&[
        "--tail",
        "0",
        "--grep",
        "(",
        "--timeout-seconds",
        "0",
        "a",
        "b",
        "--",
        "x",
    ]));
    let grep_first = parse(&argv(&["--grep", "(", "--timeout-seconds", "0", "--", "x"]));
    let usage_first = parse(&argv(&["a", "b", "--timeout-seconds", "0", "--", "x"]));
    let tail_alone = parse(&argv(&["--tail", "0"]));

    assert_eq!(
        all_bad,
        usage_after("--tail expects a whole number of lines above 0 (got '0')")
    );
    assert_eq!(
        grep_first,
        usage_after("--grep expects a regular expression (got '(')")
    );
    assert_eq!(usage_first, refused(USAGE));
    assert_eq!(
        tail_alone,
        usage_after("--tail expects a whole number of lines above 0 (got '0')")
    );
}

/// The expected text after `overbridge: `. Frozen: change only with a deliberate behaviour change.
const PARSE_ERRORS: [(&[&str], &str); 18] = [
    (
        &["--tail", "-3", "--", "x"],
        "Option '--tail' argument is ambiguous.\nDid you forget to specify the option argument for '--tail'?\nTo specify an option argument starting with a dash use '--tail=-XYZ'.",
    ),
    (&["--ws"], "Option '--ws <value>' argument missing"),
    (
        &["--ws", "--", "x"],
        "Option '--ws <value>' argument missing",
    ),
    (
        &["--ws", "-x", "--", "y"],
        "Option '--ws' argument is ambiguous.\nDid you forget to specify the option argument for '--ws'?\nTo specify an option argument starting with a dash use '--ws=-XYZ'.",
    ),
    (
        &["-p", "-x", "--", "y"],
        "Option '-p' argument is ambiguous.\nDid you forget to specify the option argument for '-p'?\nTo specify an option argument starting with a dash use '--projects=-XYZ' or '-p-XYZ'.",
    ),
    (&["-p"], "Option '-p, --projects <value>' argument missing"),
    (
        &["--force=1", "--", "y"],
        "Option '--force' does not take an argument",
    ),
    (
        &["--force=", "--", "y"],
        "Option '--force' does not take an argument",
    ),
    (
        &["--bogus", "--", "x"],
        "Unknown option '--bogus'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--bogus\"",
    ),
    (
        &["--bogus=1", "--", "x"],
        "Unknown option '--bogus'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--bogus\"",
    ),
    (
        &["--Force", "--", "x"],
        "Unknown option '--Force'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--Force\"",
    ),
    (
        &["--=x", "--", "x"],
        "Unknown option '--=x'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--=x\"",
    ),
    (
        &["--=", "--", "x"],
        "Unknown option '--='. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--=\"",
    ),
    (
        &["-x", "--", "y"],
        "Unknown option '-x'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"-x\"",
    ),
    (
        &["-xy", "--", "y"],
        "Unknown option 'x'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"x\"",
    ),
    (
        &["-fp", "a", "--", "y"],
        "Unknown option 'f'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"f\"",
    ),
    (
        &["-x=1", "--", "y"],
        "Unknown option 'x'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"x\"",
    ),
    (
        &["--no-force", "--", "y"],
        "Unknown option '--no-force'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--no-force\"",
    ),
];

#[test]
fn parse_args_errors_are_worded_as_typescript_worded_them() {
    for (args, text) in PARSE_ERRORS {
        assert_eq!(parse(&argv(args)), refused(text), "{args:?}");
    }
}

#[test]
fn shell_takes_only_ws_and_dir() {
    let cases: [(&[&str], &str); 4] = [
        (
            &["--bogus", "x", "--", "true"],
            "Unknown option '--bogus'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--bogus\"",
        ),
        (
            &["--force", "x", "--", "true"],
            "Unknown option '--force'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--force\"",
        ),
        (
            &["-pa", "--", "true"],
            "Unknown option 'p'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"p\"",
        ),
        (&["--ws"], "Option '--ws <value>' argument missing"),
    ];

    for (args, text) in cases {
        assert_eq!(parse_shell(&argv(args)), refused(text), "{args:?}");
    }
}

#[test]
fn a_number_too_large_to_hold_is_still_a_valid_count() {
    let got = parse(&argv(&[
        "--tail",
        "1e300",
        "--timeout-seconds",
        "0xffffffffffffffffff",
        "--",
        "x",
    ]));

    let Parse::Run(run) = got else {
        panic!("{got:?}")
    };

    assert_eq!(
        (run.tail, run.timeout_seconds),
        (Some(u64::MAX), Some(u64::MAX))
    );
}

#[test]
fn a_lone_dash_and_an_inline_dash_value_are_taken() {
    let lone = parse(&argv(&["-", "--", "x"]));
    let inline = parse(&argv(&["--ws=-x", "--", "y"]));

    assert_eq!(
        lone,
        Parse::Run(Box::new(Parsed {
            repo: Some("-".to_owned()),
            ws: None,
            dir: None,
            timeout_seconds: None,
            force: false,
            fresh: false,
            quiet: false,
            tail: None,
            grep: None,
            command: argv(&["x"]),
            mode: CheckRunMode::Single,
        }))
    );
    assert_eq!(
        inline,
        Parse::Run(Box::new(Parsed {
            repo: None,
            ws: Some("-x".to_owned()),
            dir: None,
            timeout_seconds: None,
            force: false,
            fresh: false,
            quiet: false,
            tail: None,
            grep: None,
            command: argv(&["y"]),
            mode: CheckRunMode::Single,
        }))
    );
}

#[test]
fn a_failing_env_command_carries_its_stderr() {
    let dir = tempfile::tempdir().unwrap();
    let system = shell::System { warn: |_| {} };

    assert_eq!(
        system.capture("echo boom >&2; exit 3", dir.path()),
        Err(CaptureError {
            command: "echo boom >&2; exit 3".into(),
            dir: dir.path().display().to_string().into(),
            reason: "boom".into(),
        })
    );
}

#[test]
fn grep_takes_what_javascript_takes() {
    let ok = ["ok", "(?<=a)b", r"\d+", "^(a|b)$"];

    for source in ok {
        assert_eq!(compile_grep(source).is_ok(), true, "{source}");
    }
    assert_eq!(
        compile_grep("(").err().map(|refusal| refusal.to_string()),
        Some(format!(
            "--grep expects a regular expression (got '(')\n{USAGE}"
        ))
    );
}

struct Fake {
    files: RefCell<HashMap<PathBuf, String>>,
    has: bool,
    captured: RefCell<Vec<String>>,
    warned: RefCell<Vec<String>>,
    output: String,
}

impl Fake {
    fn new(has: bool) -> Self {
        Self {
            files: RefCell::new(HashMap::new()),
            has,
            captured: RefCell::new(Vec::new()),
            warned: RefCell::new(Vec::new()),
            output: "A=1\0NEW=2\0PWD=/z\0".to_owned(),
        }
    }

    fn file(self, path: &str, text: &str) -> Self {
        self.files
            .borrow_mut()
            .insert(PathBuf::from(path), text.to_owned());
        self
    }
}

impl Deps for Fake {
    fn capture(&self, command: &str, dir: &Path) -> Result<String, CaptureError> {
        self.captured
            .borrow_mut()
            .push(format!("{command}@{}", dir.display()));
        Ok(self.output.clone())
    }

    fn read(&self, file: &Path) -> Option<String> {
        self.files.borrow().get(file).cloned()
    }

    fn store(&self, file: &Path, text: &str) -> std::io::Result<()> {
        self.files
            .borrow_mut()
            .insert(file.to_path_buf(), text.to_owned());
        Ok(())
    }

    fn cache_dir(&self) -> PathBuf {
        PathBuf::from("/cache")
    }

    fn base(&self) -> HashMap<String, String> {
        HashMap::from([("A".to_owned(), "1".to_owned())])
    }

    fn has(&self, _command: &str) -> bool {
        self.has
    }

    fn warn(&self, msg: &str) {
        self.warned.borrow_mut().push(msg.to_owned());
    }
}

fn spec(enter: &str, env: Option<&str>, key: &[&str]) -> Spec {
    Spec {
        enter: enter.to_owned(),
        env: env.map(str::to_owned),
        key: key.iter().map(|key_k| (*key_k).to_owned()).collect(),
    }
}

fn json_of(env: &EnvVars) -> String {
    let map: Map<String, Value> = env
        .iter()
        .map(|(key_k, val)| (key_k.clone(), Value::String(val.clone())))
        .collect();

    Value::Object(map).to_string()
}

#[test]
fn cache_keys_match_the_typescript_hash() {
    let fake = Fake::new(true)
        .file("/wt/flake.lock", "lock-body")
        .file("/wt/a/b.txt", "café\n");
    let read = |func: &Path| fake.read(func);
    let cases = [
        ("/wt", spec("nix develop -c", None, &[]), "763e4e50b6edaf4f"),
        (
            "/wt",
            spec("nix develop -c", Some("nix print-dev-env"), &["flake.lock"]),
            "84675317e4cd1862",
        ),
        (
            "/wt",
            spec(
                "direnv exec .",
                Some("direnv export"),
                &["flake.lock", "missing.txt", "a/../a/b.txt", "/a/b.txt"],
            ),
            "a0258e40401a6d1b",
        ),
        (
            "/wt/ü",
            spec("x \"q\"", Some(r"e\n"), &["./flake.lock"]),
            "fb59157b1dd74b74",
        ),
    ];

    for (dir, spec, want) in cases {
        assert_eq!(
            cache_key(Path::new(dir), &spec, &read),
            want,
            "{dir} {spec:?}"
        );
    }
}

#[test]
fn env0_lists_as_a_javascript_object_does() {
    let dup = parse_env0("A=1\0B=two=2\0=bad\0noeq\0A=3\0\0");
    let indexed = parse_env0("z=1\x08=a\x02=b\0a=2\x007=x\x01=q\0");

    assert_eq!(json_of(&dup), r#"{"A":"3","B":"two=2"}"#);
    assert_eq!(
        json_of(&indexed),
        r#"{"7":"x\u0001=q","z":"1\b=a\u0002=b","a":"2"}"#
    );
}

#[test]
fn a_capture_keeps_only_what_the_dev_shell_changed() {
    let before = HashMap::from([
        ("A".to_owned(), "1".to_owned()),
        ("B".to_owned(), "2".to_owned()),
        ("HOME".to_owned(), "/h".to_owned()),
    ]);
    let after = parse_env0(
        "A=1\0B=3\0C=4\0PWD=/x\0OLDPWD=/y\0SHLVL=2\0_=/bin/env\0HOME=/h\0q=\"\\\x01\t\0",
    );

    assert_eq!(
        json_of(&env_diff(&before, after)),
        r#"{"B":"3","C":"4","q":"\"\\\u0001\t"}"#
    );
}

#[test]
fn the_leading_program_skips_assignments_and_builtins() {
    let cases = [
        ("FOO=1 BAR=2 nix develop -c", Some("nix")),
        ("  direnv exec . ", Some("direnv")),
        ("env FOO=1 x", None),
        ("[ -f x ]", None),
        ("", None),
        ("   ", None),
        ("_a1=b cargo", Some("cargo")),
        ("1A=b cargo", Some("1A=b")),
        ("if true", None),
        ("nix-shell --run", Some("nix-shell")),
    ];

    for (command, want) in cases {
        assert_eq!(leading_program(command), want, "{command:?}");
    }
}

fn run(fake: &Fake, spec: Option<&Spec>, words: &[&str], cwd: &str) -> Invocation {
    let plain = Invocation {
        cmd: argv(words),
        cwd: PathBuf::from(cwd),
        env: Vec::new(),
        stdout: None,
    };

    invocation("app", Path::new("/wt"), spec, plain, fake).unwrap()
}

#[test]
fn no_shell_runs_the_command_as_it_is() {
    let got = run(&Fake::new(true), None, &["echo", "hi"], "/wt/sub");

    assert_eq!(
        got,
        Invocation {
            cmd: argv(&["echo", "hi"]),
            cwd: PathBuf::from("/wt/sub"),
            env: vec![],
            stdout: None
        }
    );
}

#[test]
fn an_enter_prefix_wraps_the_command_and_moves_it_to_the_cwd() {
    let got = run(
        &Fake::new(true),
        Some(&spec("nix develop -c", None, &[])),
        &["cargo", "test", "a b"],
        "/wt/sub",
    );

    assert_eq!(
        got,
        Invocation {
            cmd: argv(&[
                "sh",
                "-c",
                r#"nix develop -c sh -c 'cd "$1" && shift && exec "$@"' sh "$@""#,
                "overbridge-shell",
                "/wt/sub",
                "cargo",
                "test",
                "a b",
            ]),
            cwd: PathBuf::from("/wt"),
            env: vec![],
            stdout: None,
        }
    );
}

#[test]
fn a_shell_that_is_not_on_path_runs_bare_with_a_warning() {
    let fake = Fake::new(false);
    let prefix = run(
        &fake,
        Some(&spec("nix develop -c", None, &[])),
        &["cargo", "test"],
        "/wt",
    );
    let env = run(
        &fake,
        Some(&spec("direnv exec .", None, &[])),
        &["ls"],
        "/wt",
    );

    assert_eq!(prefix.cmd, argv(&["cargo", "test"]));
    assert_eq!(env.cmd, argv(&["ls"]));
    assert_eq!(
        fake.warned.borrow().clone(),
        vec![
            "nix not on PATH; running without app's dev shell".to_owned(),
            "direnv not on PATH; running without app's dev shell".to_owned(),
        ]
    );
}

#[test]
fn a_captured_env_is_cached_and_reused() {
    let fake = Fake::new(true);
    let shell = spec("x", Some("nix print-dev-env"), &["k"]);
    let first = run(&fake, Some(&shell), &["cargo", "test"], "/wt/sub");
    let second = run(&fake, Some(&shell), &["cargo", "test"], "/wt/sub");
    let want = Invocation {
        cmd: argv(&["cargo", "test"]),
        cwd: PathBuf::from("/wt/sub"),
        env: vec![("NEW".to_owned(), "2".to_owned())],
        stdout: None,
    };

    assert_eq!((first, second), (want.clone(), want));
    assert_eq!(
        fake.captured.borrow().clone(),
        vec!["nix print-dev-env@/wt".to_owned()]
    );
    assert_eq!(
        fake.files
            .borrow()
            .get(Path::new("/cache/app-1bb33de93336235a.json"))
            .cloned(),
        Some(r#"{"NEW":"2"}"#.to_owned())
    );
}

#[test]
fn a_torn_cache_is_captured_again() {
    let fake = Fake::new(true).file("/cache/app-1bb33de93336235a.json", "{\"NEW\":2}");
    let shell = spec("x", Some("nix print-dev-env"), &["k"]);
    let got = run(&fake, Some(&shell), &["ls"], "/wt");

    assert_eq!(got.env, vec![("NEW".to_owned(), "2".to_owned())]);
    assert_eq!(fake.captured.borrow().len(), 1);
}

struct Ws {
    _dir: tempfile::TempDir,
    env: Env,
}

fn workspace(repos: &[&str], config: Option<&str>) -> Ws {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let held: Map<String, Value> = repos
        .iter()
        .map(|res| ((*res).to_owned(), serde_json::json!({})))
        .collect();
    let state = serde_json::json!({ "version": 1, "workspaces": { "w1": { "repos": held } } });
    std::fs::create_dir_all(root.join(".overbridge")).unwrap();
    std::fs::write(root.join(".overbridge/state.json"), state.to_string()).unwrap();

    for res in repos {
        std::fs::create_dir_all(root.join("w1").join(res).join("libs/ui")).unwrap();
    }

    if let (Some(text), Some(first)) = (config, repos.first()) {
        std::fs::write(root.join("w1").join(first).join("overbridge.yml"), text).unwrap();
    }
    let env = Env {
        cwd: root.clone(),
        root,
        name: Some("w1".to_owned()),
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };

    Ws { _dir: dir, env }
}

fn plain(repo: Option<&str>) -> Parsed {
    Parsed {
        repo: repo.map(str::to_owned),
        ws: None,
        dir: None,
        timeout_seconds: None,
        force: false,
        fresh: false,
        quiet: false,
        tail: None,
        grep: None,
        command: argv(&["x"]),
        mode: CheckRunMode::Single,
    }
}

fn at(ws: &Ws, rel: &str) -> Env {
    Env {
        cwd: ws.env.root.join(rel),
        ..ws.env.clone()
    }
}

fn stop(text: &str) -> Stop {
    Stop::Refuse(text.to_owned())
}

#[test]
fn the_workspace_comes_from_the_flag_then_the_binding() {
    let ws = workspace(&["app"], None);
    let unbound = Env {
        name: None,
        ..ws.env.clone()
    };
    let named = Parsed {
        ws: Some("w1".to_owned()),
        ..plain(None)
    };
    let missing = Parsed {
        ws: Some("w9".to_owned()),
        ..plain(None)
    };
    let empty = Parsed {
        ws: Some(String::new()),
        ..plain(None)
    };
    let proto = Parsed {
        ws: Some("constructor".to_owned()),
        ..plain(None)
    };

    assert_eq!(
        locate(&unbound, &plain(None)).unwrap_err(),
        stop("not inside a workspace. Either cd into one or pass --ws <name>")
    );
    assert_eq!(locate(&unbound, &named).unwrap().ws, "w1");
    assert_eq!(
        locate(&ws.env, &missing).unwrap_err(),
        stop("no workspace 'w9'")
    );
    assert_eq!(
        locate(&ws.env, &empty).unwrap_err(),
        stop("not inside a workspace. Either cd into one or pass --ws <name>")
    );
    assert_eq!(
        locate(&ws.env, &proto).unwrap_err(),
        stop("no workspace 'constructor'")
    );
}

#[test]
fn the_repo_is_the_one_named_then_the_cwds_then_the_only_one() {
    let two = workspace(&["app", "lib"], None);
    let one = workspace(&["app"], None);
    let none = workspace(&[], None);

    assert_eq!(locate(&two.env, &plain(Some("lib"))).unwrap().repo, "lib");
    assert_eq!(
        locate(&at(&two, "w1/lib/libs"), &plain(None)).unwrap().repo,
        "lib"
    );
    assert_eq!(locate(&one.env, &plain(None)).unwrap().repo, "app");
    assert_eq!(
        locate(&two.env, &plain(None)).unwrap_err(),
        stop("name the repo to check in: overbridge check <repo> -- <cmd> (w1 holds app, lib)")
    );
    assert_eq!(
        locate(&none.env, &plain(None)).unwrap_err(),
        stop("name the repo to check in: overbridge check <repo> -- <cmd> (w1 holds no repos)")
    );
}

#[test]
fn dir_moves_the_working_folder_inside_the_repo() {
    let ws = workspace(&["app", "lib"], None);
    let root = ws.env.root.display().to_string();
    let ui = Parsed {
        dir: Some("libs/ui".to_owned()),
        ..plain(Some("app"))
    };
    let from_inside = Parsed {
        dir: Some("libs".to_owned()),
        ..plain(None)
    };
    let up = Parsed {
        dir: Some("..".to_owned()),
        ..plain(Some("app"))
    };
    let other = Parsed {
        dir: Some("../../lib".to_owned()),
        ..plain(Some("app"))
    };
    let gone = Parsed {
        dir: Some("nope".to_owned()),
        ..plain(Some("app"))
    };
    let stranger = Parsed {
        dir: Some("libs".to_owned()),
        ..plain(Some("web"))
    };
    let no_repo = Parsed {
        dir: Some("w1".to_owned()),
        ..plain(None)
    };

    assert_eq!(
        locate(&ws.env, &ui).unwrap().cwd,
        ws.env.root.join("w1/app/libs/ui")
    );
    assert_eq!(
        locate(&at(&ws, "w1/lib"), &from_inside).unwrap().cwd,
        ws.env.root.join("w1/lib/libs")
    );
    assert_eq!(
        locate(&ws.env, &up).unwrap_err(),
        stop(&format!(
            "--dir .. resolves to {root}/w1, outside app. Give a folder inside the repo, relative to its worktree (--dir libs/ui)"
        ))
    );
    assert_eq!(
        locate(&ws.env, &other).unwrap_err(),
        stop(&format!(
            "--dir ../../lib resolves to {root}/lib, outside app. Give a folder inside the repo, relative to its worktree (--dir libs/ui)"
        ))
    );
    assert_eq!(
        locate(&ws.env, &gone).unwrap_err(),
        stop(&format!(
            "--dir nope: no folder at {root}/w1/app/nope. Give a folder relative to the repo's worktree (--dir libs/ui)"
        ))
    );
    assert_eq!(
        locate(&ws.env, &stranger).unwrap_err(),
        stop("web is not in w1")
    );
    assert_eq!(
        locate(&ws.env, &no_repo).unwrap_err(),
        stop(&format!(
            "--dir w1 resolves to {root}/w1, outside every repo of w1. Give a folder inside the repo, relative to its worktree (--dir libs/ui)"
        ))
    );
}

#[test]
fn load_reads_the_repo_config_and_picks_the_cwd() {
    let ws = workspace(
        &["app", "lib"],
        Some("version: 1\nshell: nix develop -c\ncheck-inputs:\n  just lint:\n    - src/**\n"),
    );
    let inside = at(&ws, "w1/app/libs/ui");
    let found = locate(&inside, &plain(None)).unwrap();
    let target = load(&inside, &found).unwrap();
    let outside = load(&ws.env, &locate(&ws.env, &plain(Some("app"))).unwrap()).unwrap();

    assert_eq!(target.cwd, ws.env.root.join("w1/app/libs/ui"));
    assert_eq!(outside.cwd, ws.env.root.join("w1/app"));
    assert_eq!(target.dir, ws.env.root.join("w1/app"));
    assert_eq!(
        target.config["checkInputs"],
        serde_json::json!({ "just lint": ["src/**"] })
    );
    assert_eq!(target.shell_spec(), Some(spec("nix develop -c", None, &[])));
}

#[test]
fn load_refuses_a_repo_the_workspace_does_not_hold() {
    let ws = workspace(&["app"], None);
    let located = Located {
        ws: "w1".to_owned(),
        repo: "web".to_owned(),
        repos: vec!["app".to_owned()],
        cwd: ws.env.cwd.clone(),
    };

    assert_eq!(
        load(&ws.env, &located).unwrap_err(),
        stop("web is not in w1")
    );
}

#[test]
fn an_invalid_repo_config_is_refused_with_its_text() {
    let ws = workspace(&["app"], Some("version: 1\nshell: 5\n"));
    let found = locate(&ws.env, &plain(None)).unwrap();
    let file = ws.env.root.join("w1/app/overbridge.yml");

    assert_eq!(
        load(&ws.env, &found).unwrap_err(),
        stop(&format!(
            "{}:\n  shell: expected a command prefix or a mapping with enter, env, key",
            file.display()
        ))
    );
}

#[test]
fn the_owner_layer_of_the_registered_remote_applies() {
    let ws = workspace(&["app"], None);

    std::fs::write(
        ws.env.root.join("config.yml"),
        "owners:\n  acme:\n    ci:\n      gates: ['^deploy']\n",
    )
    .unwrap();
    std::fs::write(
        ws.env.root.join("repos.toml"),
        "[repos.app]\nurl = \"git@github.com:Acme/app.git\"\n",
    )
    .unwrap();
    let config = repo_config(&ws.env, &ws.env.root.join("w1/app"), "app").unwrap();

    assert_eq!(config["ci"]["gates"], serde_json::json!(["^deploy"]));
}

#[test]
fn an_unreadable_registry_is_refused_when_an_owner_layer_exists() {
    let ws = workspace(&["app"], None);

    std::fs::write(
        ws.env.root.join("config.yml"),
        "owners:\n  acme:\n    ci:\n      gates: ['^deploy']\n",
    )
    .unwrap();
    std::fs::write(ws.env.root.join("repos.toml"), "[repos").unwrap();

    assert_eq!(
        repo_config(&ws.env, &ws.env.root.join("w1/app"), "app").unwrap_err(),
        stop("repos.toml could not be read")
    );
}

/// What a mode run read: the mode, `--base`, `--targets` and `-p`.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    mode: Mode,
    base: Option<String>,
    targets: Option<Vec<String>>,
    projects: Option<Vec<String>>,
}

fn seen(
    mode: Mode,
    base: Option<&str>,
    targets: Option<&[&str]>,
    projects: Option<&[&str]>,
) -> Seen {
    let list = |words: Option<&[&str]>| words.map(argv);

    Seen {
        mode,
        base: base.map(str::to_owned),
        targets: list(targets),
        projects: list(projects),
    }
}

fn mode_of(words: &[&str]) -> Option<Seen> {
    match parse(&argv(words)) {
        Parse::Mode(run) => Some(Seen {
            mode: run.mode,
            base: run.base,
            targets: run.targets,
            projects: run.projects,
        }),
        Parse::Run(_) | Parse::Refuse(_) => None,
    }
}

#[test]
fn a_mode_reads_its_flags() {
    assert_eq!(
        mode_of(&[
            "--changed",
            "--base",
            "origin/dev",
            "--targets",
            "lint, test,,"
        ]),
        Some(seen(
            Mode::Changed,
            Some("origin/dev"),
            Some(&["lint", "test"]),
            None
        ))
    );
    assert_eq!(
        mode_of(&["x", "--graph-build", "build", "-p", "a, b"]),
        Some(seen(
            Mode::GraphBuild("build".to_owned()),
            None,
            None,
            Some(&["a", "b"])
        ))
    );
    assert_eq!(
        mode_of(&["--assertions"]),
        Some(seen(Mode::Assertions, None, None, None))
    );
    assert_eq!(
        mode_of(&["--fails-on-base", "--base", "origin/x", "--", "t"]),
        Some(seen(Mode::FailsOnBase, Some("origin/x"), None, None))
    );
}

#[test]
fn a_mode_refuses_what_runcheck_refuses() {
    let combos = [
        (
            &["--pre-commit", "--changed"][..],
            "--pre-commit takes no command and cannot combine with --assertions, --changed or --graph-build",
        ),
        (
            &["--assertions", "--", "x"][..],
            "--assertions takes no command and cannot combine with --changed or --graph-build",
        ),
        (
            &["--changed", "--fails-on-base"][..],
            "--fails-on-base takes a command and cannot combine with --changed, --assertions, --pre-commit or --graph-build",
        ),
        (
            &["--changed", "--graph-build", "t"][..],
            "--changed takes no command and cannot combine with --graph-build",
        ),
        (
            &["--changed", "--fresh"][..],
            "--fresh applies only to a plain check -- <cmd>. --changed, --assertions, --pre-commit and --graph-build take --force where they cache",
        ),
        (
            &["--changed", "--quiet"][..],
            "--quiet, --tail and --grep apply to a plain check -- <cmd>. --changed, --pre-commit and --graph-build print their own summary",
        ),
    ];

    for (words, text) in combos {
        assert_eq!(parse(&argv(words)), usage_after(text), "{words:?}");
    }
    assert_eq!(
        parse(&argv(&["--graph-build", "t", "--", "x"])),
        refused(USAGE)
    );
    assert_eq!(parse(&argv(&["a", "b", "--assertions"])), refused(USAGE));
}

#[test]
fn repos_list_as_javascript_orders_object_keys() {
    let keys = argv(&["web", "10", "api", "2", "01"]);

    assert_eq!(
        js_key_order(keys.iter()),
        argv(&["2", "10", "web", "api", "01"])
    );
}

#[test]
fn an_unreadable_state_refuses_instead_of_falling_back() {
    let ws = workspace(&["app"], None);

    std::fs::write(ws.env.meta().join("state.json"), "{").unwrap_or_default();

    assert_eq!(
        locate(&ws.env, &plain(None)).unwrap_err(),
        stop(&format!(
            "{UNREADABLE}: state.json: EOF while parsing an object at line 1 column 1"
        ))
    );
}
