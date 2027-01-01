//! `overbridge stack policy [--layers <branch>:<lines>:<files>[:independent],...] [--trunk <branch>]`: the
//! repo's resolved `stack:` rules as JSON, plus with `--layers` their plan and build steps.
//!
//! Skills read the numbers here. Exit 1 when the plan is refused (depth cap with `on-depth: refuse`).

use std::path::Path;

use ob_cli::Env;
use ob_stack::{Change, Policy, StackSection, plan, steps};
use serde_json::{Map, Value, json};

use crate::git::run_out;
use crate::{Exit, Io};

/// The usage line, printed for any argument this command does not read.
const USAGE: &str = "usage: overbridge stack policy [--layers <branch>:<lines>:<files>[:independent],...] [--trunk <branch>]";

/// A failure: `overbridge: <message>` on stderr and exit 1.
fn refuse(io: &mut Io<'_>, message: &str) -> Exit {
    writeln!(io.err, "overbridge: {message}").unwrap_or_default();

    Exit::Code(1)
}

/// One `--layers` item: `branch:lines:files`, with `:independent` for work that can land without the layers below.
fn parse_layer(text: &str) -> Option<Change> {
    let mut parts = text.split(':');
    let branch = parts.next().filter(|name| !name.is_empty())?;
    let lines = parts.next()?.parse().ok()?;
    let files = parts.next()?.parse().ok()?;
    let independent = match parts.next() {
        None => false,
        Some("independent") => true,
        Some(_) => return None,
    };

    parts.next().is_none().then(|| Change {
        branch: branch.to_owned(),
        lines,
        files,
        independent,
    })
}

/// The options: layers (None when not given) and the trunk override. None for anything else.
fn parse(args: &[&str]) -> Option<(Option<Vec<Change>>, Option<String>)> {
    let mut layers = None;
    let mut trunk = None;
    let mut rest = args.iter().copied();

    while let Some(word) = rest.next() {
        match word {
            "--layers" => {
                let value = rest.next().filter(|text| !text.starts_with("--"))?;

                layers = Some(
                    value
                        .split(',')
                        .map(parse_layer)
                        .collect::<Option<Vec<_>>>()?,
                );
            }
            "--trunk" => trunk = Some(rest.next().filter(|text| !text.is_empty())?.to_owned()),
            _ => return None,
        }
    }

    Some((layers, trunk))
}

/// The `stack:` section of a repo: the root config's top level, then its owner and repo layers, then the repo's own file.
fn section_of(
    root: Option<&Value>,
    (owner, repo): (Option<&str>, Option<&str>),
    file: Option<&Value>,
    app: Option<&Value>,
) -> Result<StackSection, String> {
    let layers = ob_config::with_app(ob_config::layers_for(root, owner, repo, file), app, repo);

    ob_config::load_section::<StackSection>(&layers)
        .and_then(StackSection::checked)
        .map_err(|fault| fault.to_string())
}

fn read_yaml(file: &Path) -> Result<Option<Value>, String> {
    match std::fs::read_to_string(file) {
        Ok(text) => ob_cli::parse_yaml(&text, &file.display().to_string())
            .map(Some)
            .map_err(|fault| fault.to_string()),
        Err(fault) if fault.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(fault) => Err(format!("{}: {fault}", file.display())),
    }
}

/// What to say when a stack of `layers` passes the depth cap of `policy`; none while it fits.
pub(crate) fn depth_stop(policy: &Policy, layers: usize) -> Option<String> {
    let max = usize::try_from(policy.max_depth)
        .ok()
        .filter(|max| *max > 0)?;

    (policy.style == ob_stack::Style::GhStack && layers > max).then(|| {
        let over = layers.saturating_sub(max);

        match policy.on_depth {
            ob_stack::OnDepth::Squash => format!(
                "the stack has {layers} layers and max-depth is {max}. Before you push, squash the top {} layers into layer {max} (stack.on-depth is squash)",
                over.saturating_add(1)
            ),
            ob_stack::OnDepth::Refuse => format!(
                "the stack has {layers} layers and max-depth is {max}. Fold the work into an existing layer. Do not add one (stack.on-depth is refuse)"
            ),
        }
    })
}

/// The section for the repo worktree `dir`.
pub(crate) fn section(env: &Env, dir: &Path) -> Result<StackSection, String> {
    let root_file = env.root.join(ob_config::ROOT_CONFIG_FILE);
    let top = read_yaml(&root_file)?;
    let own = read_yaml(&dir.join(ob_config::CONFIG_FILE))?;
    let app = ob_config::read_app_settings(&root_file).map_err(|fault| fault.to_string())?;
    let repo = ob_cli::env::repo_of(&env.root, dir);
    let owner = match repo.as_deref() {
        Some(name) => {
            let layers = ob_cli::load_root_layers(&root_file, env.vocabulary)
                .map_err(|fault| fault.to_string())?;

            ob_cli::repos::owner_of(env, layers.to_json(), name).ok_or("cannot read repos.toml")?
        }
        None => None,
    };

    section_of(
        top.as_ref(),
        (owner.as_deref(), repo.as_deref()),
        own.as_ref(),
        app.as_ref(),
    )
}

/// The default branch of the repo at `dir`, `main` when git cannot say.
fn trunk_of(dir: &Path) -> String {
    let head = run_out(
        dir,
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
    );

    head.stdout
        .strip_prefix("origin/")
        .filter(|_| head.ok)
        .map_or_else(|| "main".to_owned(), str::to_owned)
}

/// `stack policy` with its arguments after the command words: JSON on stdout.
pub(crate) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let Some((layers, trunk)) = parse(args) else {
        return refuse(io, USAGE);
    };
    let top = run_out(&env.cwd, &["rev-parse", "--show-toplevel"]);

    if !top.ok || top.stdout.is_empty() {
        return refuse(io, "run this from inside a repo worktree");
    }
    let dir = Path::new(&top.stdout);
    let found = match section(env, dir) {
        Ok(found) => found,
        Err(message) => return refuse(io, &message),
    };
    let policy = Policy::of(&found);
    let mut out = Map::new();

    out.insert("policy".to_owned(), json!(policy));

    let mut refused = false;

    if let Some(changes) = layers {
        let made = plan(&policy, &changes);
        let base = trunk.unwrap_or_else(|| trunk_of(dir));

        refused = made.refused.is_some();
        out.insert(
            "steps".to_owned(),
            json!(if refused {
                Vec::new()
            } else {
                steps(policy.style, &base, &made)
            }),
        );
        out.insert("plan".to_owned(), json!(made));
    }

    match writeln!(io.out, "{}", Value::Object(out)) {
        Ok(()) if !refused => Exit::Code(0),
        _ => Exit::Code(1),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    #[rstest]
    #[case::sized("a:120:3", Some(("a", 120, 3, false)))]
    #[case::independent("b:5:1:independent", Some(("b", 5, 1, true)))]
    #[case::no_files("a:120", None)]
    #[case::bad_number("a:x:3", None)]
    #[case::bad_flag("a:1:2:later", None)]
    #[case::extra("a:1:2:independent:x", None)]
    #[case::no_name(":1:2", None)]
    fn a_layer_is_branch_lines_files(
        #[case] text: &str,
        #[case] want: Option<(&str, u32, u32, bool)>,
    ) {
        let got = parse_layer(text)
            .map(|found| (found.branch, found.lines, found.files, found.independent));

        assert_eq!(
            got,
            want.map(|(name, lines, files, flag)| (name.to_owned(), lines, files, flag))
        );
    }

    #[rstest]
    #[case::fits(4, ob_stack::OnDepth::Squash, 4, None)]
    #[case::unlimited(0, ob_stack::OnDepth::Squash, 40, None)]
    #[case::squash(
        4,
        ob_stack::OnDepth::Squash,
        6,
        Some(
            "the stack has 6 layers and max-depth is 4. Before you push, squash the top 3 layers into layer 4 (stack.on-depth is squash)"
        )
    )]
    #[case::refuse(
        2,
        ob_stack::OnDepth::Refuse,
        3,
        Some(
            "the stack has 3 layers and max-depth is 2. Fold the work into an existing layer. Do not add one (stack.on-depth is refuse)"
        )
    )]
    fn a_stack_past_the_cap_is_stopped_with_what_to_do(
        #[case] max: u32,
        #[case] on_depth: ob_stack::OnDepth,
        #[case] layers: usize,
        #[case] want: Option<&str>,
    ) {
        let policy = Policy::of(&StackSection {
            max_depth: max,
            on_depth,
            ..StackSection::default()
        });

        assert_eq!(depth_stop(&policy, layers).as_deref(), want);
    }

    #[test]
    fn only_a_gh_stack_has_a_depth_to_stop() {
        let policy = Policy::of(&StackSection {
            style: ob_stack::Style::None,
            max_depth: 1,
            ..StackSection::default()
        });

        assert_eq!(depth_stop(&policy, 5), None);
    }

    #[test]
    fn the_repo_file_overrides_the_root_default() {
        let root = json!({"stack": {"intensity": "high", "max-depth": 3}});
        let file = json!({"stack": {"style": "none", "thresholds": {"max-lines": 900}}});
        let got = section_of(Some(&root), (None, None), Some(&file), None).expect("loads");
        let policy = Policy::of(&got);

        assert_eq!(
            (
                policy.style,
                policy.max_depth,
                policy.min_lines,
                policy.max_lines
            ),
            (ob_stack::Style::None, 3, 30, 900)
        );
    }

    #[test]
    fn a_repo_entry_in_the_root_config_beats_the_root_top_level() {
        let root =
            json!({"stack": {"max-depth": 3}, "repos": {"app": {"stack": {"max-depth": 0}}}});
        let got = section_of(Some(&root), (None, Some("app")), None, None).expect("loads");

        assert_eq!(got.max_depth, 0);
    }

    #[test]
    fn a_bad_repo_file_is_refused() {
        let file = json!({"stack": {"thresholds": {"min-lines": 5000}}});

        section_of(None, (None, None), Some(&file), None).unwrap_err();
    }
}
