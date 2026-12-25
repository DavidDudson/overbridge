use std::path::{Component, Path, PathBuf};

use ob_proto::gui::{RequestScript, ScriptLine};
use ob_request::shown;

const INTERPRETERS: [&str; 13] = [
    "sh", "bash", "zsh", "dash", "ksh", "fish", "python", "python3", "node", "ruby", "perl",
    "source", ".",
];
const INLINE_CODE: [&str; 4] = ["-c", "-e", "-m", "--eval"];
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

pub(crate) fn script(call: &Call<'_>, files: &Files<'_>) -> Option<RequestScript> {
    let cwd = Path::new(call.cwd);
    let (path, text) = if call.permission {
        prompted(call.argv, cwd, files)?
    } else {
        requested(call.argv.first()?, files)?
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
        warning: shown::script_warning(outside, text.cut),
        lines,
    })
}

fn shebang(path: PathBuf, files: &Files<'_>) -> Option<(PathBuf, Text)> {
    let text = (files.read)(&path)?;

    text.body.starts_with("#!").then_some((path, text))
}

fn requested(program: &str, files: &Files<'_>) -> Option<(PathBuf, Text)> {
    if program.starts_with('/') {
        return shebang(PathBuf::from(program), files);
    }
    if program.contains('/') {
        return None;
    }
    let found = files
        .path
        .iter()
        .map(|dir| dir.join(program))
        .find(|path| (files.runs)(path))?;

    shebang(found, files)
}

fn prompted(argv: &[String], cwd: &Path, files: &Files<'_>) -> Option<(PathBuf, Text)> {
    let [tool, command] = argv else {
        return None;
    };
    if tool != "Bash" {
        return None;
    }
    let mut moved = false;

    for piece in ob_shellview::command_pieces(command, true)? {
        let words = ob_shellview::tokenize(piece);
        let mut words = words.iter().skip_while(|word| word.contains('='));
        let Some(program) = words.next() else {
            continue;
        };
        if program == "cd" {
            moved = true;
            continue;
        }
        let name = program.rsplit('/').next().unwrap_or(program);
        let interpreted = INTERPRETERS.contains(&name);
        let target = if interpreted {
            words
                .take_while(|word| !INLINE_CODE.contains(&word.as_str()))
                .find(|word| !word.starts_with('-'))
        } else {
            Some(program).filter(|word| word.contains('/'))
        };
        let Some(target) = target else {
            continue;
        };
        if moved && !target.starts_with('/') {
            continue;
        }
        let path = normalize(&cwd.join(target));
        let found = if interpreted {
            (files.read)(&path).map(|text| (path, text))
        } else {
            shebang(path, files)
        };
        if found.is_some() {
            return found;
        }
    }

    None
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
