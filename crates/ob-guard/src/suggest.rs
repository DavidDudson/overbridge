//! A compile or test run outside the check queue: finding the program (`uncheckedTool` in `src/guard.ts`) and the exact
//! `overbridge check` command to run instead (`src/check-suggest.ts`).

use std::sync::LazyLock;

use ob_shellview::Invocation;
use ob_shellview::js::{group, is_match, re, replace_with, trim};
use regress::Regex;

static BUILD_TARGET: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:build|compile)(?:[:-].*)?$", ""));
static GRAPH_FLAG: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"^(?:-t|--targets?|-p|--projects?|--base|--output-style)(?:=|$)",
        "",
    )
});
static PROJECTS_FLAG: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:-p|--projects)(?:=(.*))?$", ""));
static TARGETS_FLAG: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:-t|--targets?)(?:=(.*))?$", ""));
static TARGET_FLAG: LazyLock<Regex> = LazyLock::new(|| re(r"^--target(?:=(.*))?$", ""));
static BASE_FLAG: LazyLock<Regex> = LazyLock::new(|| re(r"^--base(?:=(.*))?$", ""));
static PLAIN_WORD: LazyLock<Regex> = LazyLock::new(|| re(r"^[\w@%+=:,./-]+$", ""));
static ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| re(r"^([A-Za-z_]\w*)=(.*)$", "s"));

/// The first of `programs` that the command runs directly, else a package script named in `scripts` (by its name before any `:`), as written.
pub(crate) fn unchecked_tool(
    calls: &[Invocation],
    programs: &[String],
    scripts: &[String],
) -> Option<String> {
    programs
        .iter()
        .find(|p| calls.iter().any(|c| &c.program == *p))
        .cloned()
        .or_else(|| {
            calls
                .iter()
                .find(|c| {
                    c.is_package_script
                        && scripts
                            .iter()
                            .any(|s| Some(s.as_str()) == c.program.split(':').next())
                })
                .map(|c| c.program.clone())
        })
}

/// `arg` for a shell word: as is when it is plain, else single-quoted.
pub(crate) fn shell_quote(arg: &str) -> String {
    if is_match(&PLAIN_WORD, arg) {
        arg.to_owned()
    } else {
        format!("'{}'", arg.replace('\'', "'\\''"))
    }
}

/// The values of a list flag (`-p a,b`, `-p a b`, `--projects=a,b`), split on commas; `None` when the flag is absent.
fn flag_values(args: &[String], flag: &Regex) -> Option<Vec<String>> {
    let lists: Vec<Vec<String>> = args
        .iter()
        .enumerate()
        .filter_map(|(i, w)| {
            let m = flag.find(w)?;

            Some(if let Some(value) = group(&m, w, 1) {
                vec![value.to_owned()]
            } else {
                let rest = args.get(i + 1..).unwrap_or_default();
                let end = rest
                    .iter()
                    .position(|x| x.starts_with('-'))
                    .unwrap_or(rest.len());

                rest.iter().take(end).cloned().collect()
            })
        })
        .collect();

    (!lists.is_empty()).then(|| {
        lists
            .iter()
            .flatten()
            .flat_map(|v| v.split(','))
            .map(|v| trim(v).to_owned())
            .filter(|v| !v.is_empty())
            .collect()
    })
}

/// How an nx call names what it builds.
#[derive(Debug, PartialEq, Eq)]
struct NxBuild {
    target: String,
    projects: Option<Vec<String>>,
    affected: bool,
    base: Option<String>,
}

fn is_build(target: &str) -> bool {
    is_match(&BUILD_TARGET, target)
}

/// How an nx call names what it builds, or `None` when it is no build: `run-many -t build -p a,b`, `run a:build`, `affected -t build`, `build a`.
fn nx_build_of(args: &[String]) -> Option<NxBuild> {
    let positionals: Vec<&String> = args.iter().filter(|a| !a.starts_with('-')).collect();
    let sub = positionals.first()?.as_str();
    let first_rest = positionals.get(1).map(|s| s.as_str());

    if args
        .iter()
        .any(|a| a.starts_with('-') && !is_match(&GRAPH_FLAG, a))
    {
        return None;
    }

    let base = flag_values(args, &BASE_FLAG)
        .and_then(|v| v.into_iter().next())
        .filter(|b| !b.is_empty());
    let only = |target: &str, projects: Option<Vec<String>>, affected: bool| NxBuild {
        target: target.to_owned(),
        projects,
        affected,
        base: base.clone(),
    };

    match sub {
        "run" => {
            // `project:target[:configuration]`; a configuration cannot be passed on
            let parts: Vec<&str> = first_rest.unwrap_or_default().split(':').collect();

            match parts.as_slice() {
                [project, target] if !project.is_empty() && is_build(target) => {
                    Some(only(target, Some(vec![(*project).to_owned()]), false))
                }
                _ => None,
            }
        }
        "run-many" | "affected" => {
            let target = flag_values(args, &TARGETS_FLAG)
                .unwrap_or_default()
                .into_iter()
                .find(|t| is_build(t))
                .or_else(|| {
                    flag_values(args, &TARGET_FLAG)?
                        .into_iter()
                        .find(|t| is_build(t))
                })?;

            Some(only(
                &target,
                flag_values(args, &PROJECTS_FLAG),
                sub == "affected",
            ))
        }
        // `nx build app` is `nx run app:build`
        _ if is_build(sub) => first_rest
            .filter(|p| !p.is_empty())
            .map(|p| only(sub, Some(vec![p.to_owned()]), false)),
        _ => None,
    }
}

/// The words that run `inv` again, with the package manager and runner dropped where the check can run the program by name.
fn words_of(inv: &Invocation) -> Vec<String> {
    if inv.is_package_script {
        return std::iter::once(inv.manager.clone().unwrap_or_else(|| "npm".to_owned()))
            .chain(inv.manager_flags.iter().cloned())
            .chain(["run".to_owned(), inv.program.clone()])
            .chain(inv.args.iter().cloned())
            .collect();
    }

    inv.program
        .split(' ')
        .map(str::to_owned)
        .chain(inv.args.iter().cloned())
        .collect()
}

/// `NAME=value` words for the front of the command: they set the check's own environment, so they cannot follow `--`.
fn env_prefix(env: &[String]) -> String {
    env.iter()
        .map(|w| {
            replace_with(&ASSIGNMENT, w, false, |m| {
                format!(
                    "{}={}",
                    group(m, w, 1).unwrap_or_default(),
                    shell_quote(group(m, w, 2).unwrap_or_default())
                )
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The check command for the refused command: `overbridge check <repo> -- <words>`, or `--graph-build <target> ...` when it builds
/// several projects at once. `unchecked` names the program the guard matched.
pub(crate) fn suggest_check(calls: &[Invocation], unchecked: &str, repo: &str) -> Option<String> {
    let inv = calls.iter().find(|i| i.program == unchecked)?;
    let build = if inv.program == "nx" {
        nx_build_of(&inv.args)
    } else {
        None
    };
    let lead = if inv.env.is_empty() {
        String::new()
    } else {
        format!("{} ", env_prefix(&inv.env))
    };
    let base = format!("{lead}overbridge check {repo}");

    Some(match build {
        Some(b) => {
            let mut parts = vec![format!("--graph-build {}", shell_quote(&b.target))];

            if let Some(projects) = b.projects.as_ref().filter(|p| !p.is_empty()) {
                parts.push(format!("-p {}", shell_quote(&projects.join(","))));
            }

            if b.affected {
                parts.push(format!(
                    "--affected{}",
                    b.base
                        .as_deref()
                        .map_or_default(|base| format!(" --base {}", shell_quote(base)))
                ));
            }

            format!("{base} {}", parts.join(" "))
        }
        None => format!(
            "{base} -- {}",
            words_of(inv)
                .iter()
                .map(|w| shell_quote(w))
                .collect::<Vec<_>>()
                .join(" ")
        ),
    })
}

#[cfg(test)]
mod tests {
    use ob_shellview::command_invocations;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn strings(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| (*w).to_owned()).collect()
    }

    #[rstest]
    #[case::program("nx build app", &["nx"], &[], Some("nx"))]
    #[case::wrapped("timeout 5 bunx nx build", &["nx"], &[], Some("nx"))]
    #[case::none("git status", &["nx"], &[], None)]
    #[case::script("pnpm build", &[], &["build"], Some("build"))]
    #[case::script_with_colon("npm run test:unit", &[], &["test"], Some("test:unit"))]
    #[case::not_a_script("git build", &[], &["build"], None)]
    fn finds_the_tool(
        #[case] cmd: &str,
        #[case] programs: &[&str],
        #[case] scripts: &[&str],
        #[case] want: Option<&str>,
    ) {
        let got = unchecked_tool(
            &command_invocations(cmd),
            &strings(programs),
            &strings(scripts),
        );

        assert_eq!(got.as_deref(), want);
    }

    #[rstest]
    #[case::plain(
        "vitest run a.ts",
        "vitest",
        "app",
        Some("overbridge check app -- vitest run a.ts")
    )]
    #[case::quoted(
        "vitest run 'a b.ts'",
        "vitest",
        "app",
        Some("overbridge check app -- vitest run 'a b.ts'")
    )]
    #[case::env(
        "CI=1 vitest run",
        "vitest",
        "app",
        Some("CI=1 overbridge check app -- vitest run")
    )]
    #[case::graph(
        "nx run-many -t build -p a,b",
        "nx",
        "app",
        Some("overbridge check app --graph-build build -p a,b")
    )]
    #[case::graph_run(
        "nx run web:build",
        "nx",
        "app",
        Some("overbridge check app --graph-build build -p web")
    )]
    #[case::graph_affected(
        "nx affected -t build --base=main",
        "nx",
        "app",
        Some("overbridge check app --graph-build build --affected --base main")
    )]
    #[case::other_flag(
        "nx run-many -t build --parallel=2",
        "nx",
        "app",
        Some("overbridge check app -- nx run-many -t build --parallel=2")
    )]
    #[case::script(
        "pnpm --filter web build",
        "build",
        "app",
        Some("overbridge check app -- pnpm --filter web run build")
    )]
    #[case::missing("ls", "nx", "app", None)]
    fn suggests_the_check(
        #[case] cmd: &str,
        #[case] unchecked: &str,
        #[case] repo: &str,
        #[case] want: Option<&str>,
    ) {
        assert_eq!(
            suggest_check(&command_invocations(cmd), unchecked, repo).as_deref(),
            want
        );
    }

    #[test]
    fn list_flags_split_on_commas() {
        let args = strings(&["-p", "a,b", "c", "-t", "x"]);

        assert_eq!(
            flag_values(&args, &PROJECTS_FLAG),
            Some(strings(&["a", "b", "c"]))
        );
        assert_eq!(flag_values(&args, &BASE_FLAG), None);
    }
}
