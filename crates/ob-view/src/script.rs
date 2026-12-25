use std::path::{Component, Path, PathBuf};

use ob_proto::gui::{RequestScript, ScriptLine};
use ob_request::shown;

struct Interpreter {
    names: &'static [&'static str],
    inline: &'static [&'static str],
    valued: &'static [&'static str],
}

const SHELLS: [&str; 6] = ["sh", "bash", "zsh", "dash", "ksh", "fish"];
const INTERPRETERS: [Interpreter; 6] = [
    Interpreter {
        names: &SHELLS,
        inline: &["-c"],
        valued: &["-o", "-O"],
    },
    Interpreter {
        names: &["python", "python3"],
        inline: &["-c", "-m"],
        valued: &["-W", "-X"],
    },
    Interpreter {
        names: &["node"],
        inline: &["-e", "-p", "--eval"],
        valued: &["-r", "--require"],
    },
    Interpreter {
        names: &["ruby"],
        inline: &["-e"],
        valued: &["-I", "-r"],
    },
    Interpreter {
        names: &["perl"],
        inline: &["-e"],
        valued: &["-I"],
    },
    Interpreter {
        names: &["source", "."],
        inline: &[],
        valued: &[],
    },
];
const WRAPPERS: [&str; 10] = [
    "sudo", "doas", "env", "timeout", "nohup", "nice", "exec", "time", "command", "setsid",
];
const WRAPPER_VALUED: [&str; 6] = ["-u", "-g", "-n", "-k", "-s", "-C"];
const MOVES: [&str; 3] = ["cd", "pushd", "popd"];
const DEVICES: [&str; 4] = ["/dev/null", "/dev/stdin", "/dev/stdout", "/dev/stderr"];

pub(crate) struct Text {
    pub body: String,
    pub cut: bool,
}

pub(crate) struct Files<'a> {
    pub read: &'a dyn Fn(&Path) -> Option<Text>,
    pub runs: &'a dyn Fn(&Path) -> bool,
    pub exists: &'a dyn Fn(&Path) -> bool,
    pub path: &'a [PathBuf],
}

pub(crate) struct Call<'a> {
    pub argv: &'a [String],
    pub permission: bool,
    pub cwd: &'a str,
}

struct Found {
    path: PathBuf,
    text: Text,
    more: usize,
}

struct Target<'w> {
    word: &'w str,
    interpreted: bool,
}

pub(crate) fn script(call: &Call<'_>, files: &Files<'_>) -> Option<RequestScript> {
    let cwd = Path::new(call.cwd);
    let Found { path, text, more } = if call.permission {
        prompted(call.argv, cwd, files)?
    } else {
        requested(call.argv, cwd, files)?
    };
    let worktree = cwd
        .ancestors()
        .find(|dir| (files.exists)(&dir.join(".git")))
        .unwrap_or(cwd);
    let lines: Vec<ScriptLine> = text
        .body
        .lines()
        .enumerate()
        .map(|(at, line)| ScriptLine {
            text: shown::script_line(line),
            outside: !(at == 0 && line.starts_with("#!")) && reaches_outside(line, cwd, worktree),
        })
        .collect();
    let outside = lines.iter().filter(|line| line.outside).count();

    Some(RequestScript {
        path: shown::escape_arg(&path.to_string_lossy()),
        warning: shown::script_warning(outside, text.cut, more),
        lines,
    })
}

fn name_of(program: &str) -> &str {
    program.rsplit('/').next().unwrap_or(program)
}

fn target(words: &[String]) -> Option<Target<'_>> {
    let mut words = words.iter().map(String::as_str);
    let mut program = words.find(|word| !word.contains('='))?;

    while WRAPPERS.contains(&name_of(program)) {
        program = loop {
            let word = words.next()?;
            if WRAPPER_VALUED.contains(&word) {
                words.next()?;
            } else if !(word.starts_with('-')
                || word.contains('=')
                || word.starts_with(|at: char| at.is_ascii_digit()))
            {
                break word;
            }
        };
    }
    let name = name_of(program);
    let Some(interpreter) = INTERPRETERS.iter().find(|row| row.names.contains(&name)) else {
        return Some(Target {
            word: program,
            interpreted: false,
        });
    };
    let shell = SHELLS.contains(&name);

    while let Some(word) = words.next() {
        let cluster = shell && word.starts_with('-') && !word.starts_with("--");
        if interpreter.inline.contains(&word) || (cluster && word.contains('c')) {
            return None;
        }
        if interpreter.valued.contains(&word) || (cluster && word.ends_with(['o', 'O'])) {
            words.next();
        } else if !word.starts_with('-') {
            return Some(Target {
                word,
                interpreted: true,
            });
        }
    }

    None
}

fn open(target: &Target<'_>, cwd: &Path, files: &Files<'_>) -> Option<(PathBuf, Text)> {
    let path = normalize(&cwd.join(target.word));
    let text = (files.read)(&path)?;

    (target.interpreted || text.body.starts_with("#!")).then_some((path, text))
}

fn requested(argv: &[String], cwd: &Path, files: &Files<'_>) -> Option<Found> {
    let target = target(argv)?;
    let (path, text) = if target.interpreted || target.word.contains('/') {
        open(&target, cwd, files)?
    } else {
        let found = files
            .path
            .iter()
            .map(|dir| dir.join(target.word))
            .find(|path| (files.runs)(path))?;
        let text = (files.read)(&found).filter(|text| text.body.starts_with("#!"))?;
        (found, text)
    };

    Some(Found {
        path,
        text,
        more: 0,
    })
}

fn prompted(argv: &[String], cwd: &Path, files: &Files<'_>) -> Option<Found> {
    let [tool, command] = argv else {
        return None;
    };
    if tool != "Bash" {
        return None;
    }
    let mut moved = false;
    let mut first = None;
    let mut more = 0_usize;

    for piece in ob_shellview::command_pieces(command, true)? {
        let words: Vec<String> = ob_shellview::tokenize(piece)
            .iter()
            .map(|word| word.replace(['"', '\''], ""))
            .collect();
        let Some(target) = target(&words) else {
            continue;
        };
        if MOVES.contains(&target.word) {
            moved = true;
            continue;
        }
        if !target.interpreted && !target.word.contains('/') {
            continue;
        }
        if moved && !target.word.starts_with('/') {
            more = more.saturating_add(1);
            continue;
        }
        let Some(found) = open(&target, cwd, files) else {
            continue;
        };
        if first.is_none() {
            first = Some(found);
        } else {
            more = more.saturating_add(1);
        }
    }

    first.map(|(path, text)| Found { path, text, more })
}

fn normalize(path: &Path) -> PathBuf {
    let mut kept = PathBuf::new();

    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                kept.pop();
            }
            other @ (Component::Prefix(_) | Component::RootDir | Component::Normal(_)) => {
                kept.push(other);
            }
        }
    }

    kept
}

fn reaches_outside(line: &str, cwd: &Path, worktree: &Path) -> bool {
    let code = line.trim_start();
    if code.starts_with('#') || code.starts_with("//") {
        return false;
    }
    if code.contains("://") {
        return true;
    }

    code.split(|at: char| at.is_whitespace() || "\"'`=:,;()<>|&[]".contains(at))
        .any(|word| {
            if word.starts_with('~') || word.starts_with("$HOME") || word.starts_with("${HOME}") {
                return true;
            }
            let leaves = word.starts_with('/') || word.split('/').any(|part| part == "..");

            leaves && !DEVICES.contains(&word) && !normalize(&cwd.join(word)).starts_with(worktree)
        })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn run(argv: &[&str], permission: bool, held: &[(&str, &str)]) -> Option<RequestScript> {
        let held: BTreeMap<PathBuf, String> = held
            .iter()
            .map(|(path, body)| (PathBuf::from(path), (*body).to_owned()))
            .collect();
        let argv: Vec<String> = argv.iter().map(|arg| (*arg).to_owned()).collect();

        script(
            &Call {
                argv: &argv,
                permission,
                cwd: "/ws/repo/sub",
            },
            &Files {
                read: &|path| {
                    held.get(path).map(|body| Text {
                        body: body.clone(),
                        cut: false,
                    })
                },
                runs: &|path| held.contains_key(path),
                exists: &|path| path == Path::new("/ws/repo/.git"),
                path: &[PathBuf::from("/bin")],
            },
        )
    }

    #[rstest]
    #[case::absolute(&["/opt/x"], false, Some(r#""/opt/x""#))]
    #[case::on_the_path(&["tool"], false, Some(r#""/bin/tool""#))]
    #[case::binary_or_data(&["/opt/data"], false, None)]
    #[case::argument_is_not_run(&["cat", "/opt/x"], false, None)]
    #[case::interpreted(&["Bash", "FOO=1 bash -x run.sh > log 2>&1"], true, Some(r#""/ws/repo/sub/run.sh""#))]
    #[case::direct(&["Bash", "true && ../x.sh"], true, Some(r#""/ws/repo/x.sh""#))]
    #[case::inline_code(&["Bash", "bash -c run.sh"], true, None)]
    #[case::relative_after_cd(&["Bash", "cd /tmp && bash run.sh"], true, None)]
    #[case::another_tool(&["Read", "bash run.sh"], true, None)]
    #[case::sudo(&["sudo", "-u", "root", "/opt/x"], false, Some(r#""/opt/x""#))]
    #[case::wrapped(&["Bash", "timeout 5 bash run.sh"], true, Some(r#""/ws/repo/sub/run.sh""#))]
    #[case::quoted(&["Bash", "bash \"run.sh\""], true, Some(r#""/ws/repo/sub/run.sh""#))]
    #[case::errexit(&["Bash", "bash -e run.sh"], true, Some(r#""/ws/repo/sub/run.sh""#))]
    #[case::option_value(&["Bash", "bash -euo pipefail run.sh"], true, Some(r#""/ws/repo/sub/run.sh""#))]
    #[case::login_command(&["Bash", "bash -lc run.sh"], true, None)]
    #[case::relative_after_pushd(&["Bash", "pushd /tmp && bash run.sh"], true, None)]
    fn finds_the_script_a_command_runs(
        #[case] argv: &[&str],
        #[case] permission: bool,
        #[case] want: Option<&str>,
    ) {
        let held = [
            ("/opt/x", "#!/bin/sh\n"),
            ("/bin/tool", "#!/bin/sh\n"),
            ("/opt/data", "plain"),
            ("/ws/repo/sub/run.sh", "echo"),
            ("/ws/repo/x.sh", "#!/bin/sh\n"),
        ];

        let found = run(argv, permission, &held);

        assert_eq!(found.as_ref().map(|script| script.path.as_str()), want);
    }

    #[test]
    fn says_when_more_scripts_run_than_are_shown() {
        let held = [("/ws/repo/sub/run.sh", "echo")];

        let found = run(&["Bash", "bash run.sh && sh run.sh"], true, &held);

        assert!(found.is_some_and(|script| script.warning.ends_with("Scripts not shown: 1.")));
    }

    #[rstest]
    #[case::inside_relative("cat ./a ../b", false)]
    #[case::inside_absolute("cat /ws/repo/a", false)]
    #[case::discard("x >/dev/null", false)]
    #[case::comment("# see /etc/hosts", false)]
    #[case::absolute("rm -rf /etc/x", true)]
    #[case::climbs_out("cat ../../other/a", true)]
    #[case::home("cp a ~/b", true)]
    #[case::home_variable("cp a \"${HOME}/b\"", true)]
    #[case::sibling_prefix("cat /ws/repo-2/a", true)]
    #[case::flag_value("tool --out=/tmp/x", true)]
    #[case::url("curl https://example.com", true)]
    fn marks_lines_that_leave_the_worktree(#[case] line: &str, #[case] want: bool) {
        let body = format!("#!/usr/bin/env bash\n{line}\n");

        let found = run(&["/opt/x"], false, &[("/opt/x", &body)]);
        let marks: Option<Vec<bool>> =
            found.map(|script| script.lines.iter().map(|line| line.outside).collect());

        assert_eq!(marks, Some(vec![false, want]));
    }
}
