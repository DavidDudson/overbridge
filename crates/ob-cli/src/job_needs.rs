//! The `needs` edges of a head's checks, read from its workflow files.

use std::path::Path;

use serde_json::Value;

/// One workflow file's jobs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Workflow {
    name: String,
    jobs: Vec<Job>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Job {
    key: String,
    name: String,
    needs: Vec<String>,
}

fn words(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::String(one)) => vec![one.clone()],
        Some(Value::Array(many)) => many
            .iter()
            .filter_map(|item| item.as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    }
}

/// The workflow at `path`; GitHub names one without a `name` after its path.
pub(crate) fn parse(path: &str, text: &str) -> Option<Workflow> {
    let file: Value = serde_saphyr::from_str(text).ok()?;
    let jobs = file
        .get("jobs")?
        .as_object()?
        .iter()
        .map(|(key, job)| Job {
            key: key.clone(),
            name: job
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(key)
                .to_owned(),
            needs: words(job.get("needs")),
        })
        .collect();

    Some(Workflow {
        name: file
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(path)
            .to_owned(),
        jobs,
    })
}

/// The workflow files of commit `rev`, read through `git`; none when the commit is not there.
pub(crate) fn at(git: impl Fn(&[&str]) -> Option<String>, rev: &str) -> Vec<Workflow> {
    let listed = git(&["ls-tree", "--name-only", rev, ".github/workflows/"]).unwrap_or_default();

    listed
        .lines()
        .filter(|path| {
            Path::new(path)
                .extension()
                .is_some_and(|ext| ext == "yml" || ext == "yaml")
        })
        .filter_map(|path| parse(path, &git(&["show", &format!("{rev}:{path}")])?))
        .collect()
}

/// The `needs` of `checks`, `(workflow, name)` pairs, from the first of `revs` that holds workflow files.
pub fn needs_at(
    git: impl Fn(&[&str]) -> Option<String>,
    revs: &[&str],
    checks: &[(&str, &str)],
) -> Vec<Vec<String>> {
    let workflows = revs
        .iter()
        .map(|rev| at(&git, rev))
        .find(|found| !found.is_empty())
        .unwrap_or_default();

    needs(&workflows, checks)
}

/// The job that ran check `check`: a matrix adds ` (…)`, a called workflow adds ` / …`, and a
/// name holding an expression matches by what comes before it.
fn job_of<'a>(workflow: &'a Workflow, check: &'a str) -> Option<&'a Job> {
    let caller = check.split_once(" / ").map_or(check, |(caller, _)| caller);
    let bare = |name: &'a str| name.split_once(" (").map_or(name, |(bare, _)| bare);
    let exact = [check, bare(check), caller, bare(caller)]
        .into_iter()
        .find_map(|name| workflow.jobs.iter().find(|job| job.name == name));

    exact.or_else(|| {
        workflow
            .jobs
            .iter()
            .filter_map(|job| {
                let (fixed, _) = job.name.split_once("${{")?;

                (!fixed.is_empty() && check.starts_with(fixed)).then_some((fixed.len(), job))
            })
            .max_by_key(|(length, _)| *length)
            .map(|(_, job)| job)
    })
}

/// For each of `checks`, a `(workflow, name)` pair, the names of those of its workflow it waits on.
pub(crate) fn needs(workflows: &[Workflow], checks: &[(&str, &str)]) -> Vec<Vec<String>> {
    checks
        .iter()
        .map(|(workflow, name)| {
            let Some(found) = workflows.iter().find(|each| each.name == *workflow) else {
                return Vec::new();
            };
            let Some(job) = job_of(found, name) else {
                return Vec::new();
            };

            checks
                .iter()
                .filter(|(other, peer)| {
                    other == workflow
                        && job_of(found, peer).is_some_and(|peer| job.needs.contains(&peer.key))
                })
                .map(|(_, peer)| (*peer).to_owned())
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{needs, parse};

    const CI: &str = r"
name: CI
jobs:
  changes:
    runs-on: x
  test:
    name: test ${{ matrix.os }}
    needs: changes
  rust:
    needs: [changes]
  ok:
    name: ci-ok
    needs: [test, rust]
  gui:
    name: lint / gui
    needs: changes
  report:
    needs: gui
";

    #[test]
    fn matrix_and_called_jobs_resolve_to_the_checks_they_wait_on() {
        let workflows = [parse(".github/workflows/ci.yml", CI).unwrap()];
        let checks = [
            ("CI", "changes"),
            ("CI", "test linux"),
            ("CI", "rust / gui"),
            ("CI", "ci-ok"),
            ("Other", "changes"),
            ("CI", "lint / gui"),
            ("CI", "report"),
        ];

        let got = needs(&workflows, &checks);

        assert_eq!(
            got,
            [
                vec![],
                vec!["changes"],
                vec!["changes"],
                vec!["test linux", "rust / gui"],
                vec![],
                vec!["changes"],
                vec!["lint / gui"],
            ]
        );
    }
}
