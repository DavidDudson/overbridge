//! From the next major release `gh stack submit` is refused while a layer it pushes has an undecided finding.

use ob_shellview::Vocabulary;
use std::path::{Path, PathBuf};

use ob_shellview::command_invocations;

use crate::gh_write::without_repo;
use crate::tools::Scope;

/// A layer's branch and the number of its PR, when it has one.
type Layer = (String, Option<u64>);

/// The folder of each `gh stack submit` that `command` runs, as its `cd`s leave it.
fn submit_dirs(
    command: &str,
    cwd: &Path,
    expand: impl Fn(&Path, &str) -> PathBuf,
    vocabulary: Vocabulary,
) -> Vec<PathBuf> {
    command_invocations(command, vocabulary)
        .iter()
        .scan(cwd.to_path_buf(), |dir, call| {
            if call.program == "cd"
                && let Some(to) = call.args.iter().find(|word| !word.starts_with('-'))
            {
                *dir = expand(dir, to);
            }
            let words: Vec<&str> = without_repo(&call.args)
                .filter(|word| !word.starts_with('-'))
                .take(2)
                .collect();
            let submits = call.program == "gh" && words == ["stack", "submit"];

            Some(submits.then(|| dir.clone()))
        })
        .flatten()
        .collect()
}

/// The first refusal among the layers of the stacks `dirs` submit. A folder whose layers are unknown is refused.
fn held(
    next_major: bool,
    dirs: &[PathBuf],
    layers: impl Fn(&Path) -> Option<(String, Vec<Layer>)>,
    findings: impl Fn(&str, &Layer) -> Option<String>,
) -> Option<String> {
    dirs.iter().filter(|_| next_major).find_map(|dir| {
        let Some((repo, layers)) = layers(dir) else {
            return Some(
                "cannot tell which layers this `gh stack submit` pushes, so their findings cannot be checked. Run it from the repo's folder on a stack branch".to_owned(),
            );
        };

        layers.iter().find_map(|layer| findings(&repo, layer))
    })
}

fn layers_at(scope: &Scope<'_>, dir: &Path) -> Option<(String, Vec<Layer>)> {
    let rel = dir.strip_prefix(&scope.ws_path).ok()?;
    let repo = rel.components().next()?.as_os_str().to_str()?;
    let branch = ob_stacks::current_branch(dir)?;
    let stacks = ob_stacks::local_stacks(&scope.ctx.root, repo).ok()?;
    let layers = ob_stacks::containing(&stacks, &branch).map_or_else(
        || vec![(branch.clone(), None)],
        |stack| {
            stack
                .layers
                .iter()
                .map(|layer| (layer.branch.clone(), layer.pr))
                .collect()
        },
    );

    Some((repo.to_owned(), layers))
}

fn findings_of(scope: &Scope<'_>, repo: &str, (branch, pr): &Layer) -> Option<String> {
    let root = &scope.ctx.root;
    // a review thread's finding names the repo as GitHub does
    let remote = ob_config::registry(root)
        .into_iter()
        .find(|(name, _)| name == repo)
        .and_then(|(_, slug)| slug.rsplit('/').next().map(str::to_owned));
    let names: Vec<&str> = std::iter::once(repo).chain(remote.as_deref()).collect();
    let meta = root.join(".overbridge");

    ob_findings::refusal(
        branch,
        &ob_findings::undecided(&meta, &scope.ctx.ws, &names, branch, *pr),
    )
}

pub(crate) fn refusal(command: &str, scope: &Scope<'_>, cwd: &Path) -> Option<String> {
    if !command.contains("submit") {
        return None;
    }
    let dirs = submit_dirs(
        command,
        cwd,
        |dir, to| scope.expand_in(dir, to),
        scope.vocabulary,
    );

    held(
        scope.ctx.next_major,
        &dirs,
        |dir| layers_at(scope, dir),
        |repo, layer| findings_of(scope, repo, layer),
    )
}

#[cfg(test)]
mod tests {
    const WORDS: Vocabulary = ob_provider_all::PROVIDERS.vocabulary();

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::here("gh stack submit --auto", &["/ws/app"])]
    #[case::moved("cd ../lib && gh stack submit", &["/ws/app/../lib"])]
    #[case::wrapped("bash -c 'gh stack submit'", &["/ws/app"])]
    #[case::pushed("gh stack push", &[])]
    #[case::quoted("echo 'gh stack submit'", &[])]
    fn finds_what_submits(#[case] command: &str, #[case] want: &[&str]) {
        let got = submit_dirs(command, Path::new("/ws/app"), |dir, to| dir.join(to), WORDS);

        assert_eq!(got, want.iter().map(PathBuf::from).collect::<Vec<_>>());
    }

    #[rstest]
    #[case::stable(false, "low", None)]
    #[case::a_lower_layer(true, "low", Some("low is held"))]
    #[case::none(true, "elsewhere", None)]
    fn any_layer_holds_the_submit(
        #[case] next_major: bool,
        #[case] undecided: &str,
        #[case] want: Option<&str>,
    ) {
        let got = held(
            next_major,
            &[PathBuf::from("/ws/app")],
            |_| {
                Some((
                    "app".to_owned(),
                    vec![("low".to_owned(), None), ("top".to_owned(), None)],
                ))
            },
            |_, (branch, _)| (branch == undecided).then(|| format!("{branch} is held")),
        );

        assert_eq!(got.as_deref(), want);
    }
}
