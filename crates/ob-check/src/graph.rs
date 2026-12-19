//! `overbridge check <repo> --graph-build <target>`: one `nx run <project>:<target>` per project, each its own check, in
//! project-graph order (dependencies first), stopping at the first failure.
//!
//! The port of `src/graph-build.ts`; the goldens in `tests/graph/` were recorded from the TypeScript module.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

#[cfg(test)]
#[path = "graph_tests.rs"]
mod tests;

/// The parts of `nx graph --file` this reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NxGraph {
    /// Project name to the names of its targets.
    targets: BTreeMap<String, Vec<String>>,
    /// Project name to the projects it depends on, inside the workspace.
    deps: BTreeMap<String, Vec<String>>,
}

impl NxGraph {
    fn has(&self, project: &str, target: &str) -> bool {
        self.targets
            .get(project)
            .is_some_and(|names| names.iter().any(|name| name == target))
    }

    fn deps_of(&self, project: &str) -> &[String] {
        self.deps.get(project).map_or(&[], Vec::as_slice)
    }
}

/// The graph from the JSON `nx graph --file` wrote; none when the shape is wrong.
pub(crate) fn parse_nx_graph(raw: &Value) -> Option<NxGraph> {
    let graph = raw.get("graph")?;
    let nodes = graph.get("nodes")?.as_object()?;
    let targets: BTreeMap<String, Vec<String>> = nodes
        .iter()
        .map(|(name, node)| {
            let names = node
                .pointer("/data/targets")
                .and_then(Value::as_object)
                .map_or_else(Vec::new, |found| found.keys().cloned().collect());

            (name.clone(), names)
        })
        .collect();
    let deps = graph
        .get("dependencies")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(name, list)| {
            let kept = list
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|dep| dep.get("target").and_then(Value::as_str))
                .filter(|target| targets.contains_key(*target))
                .map(str::to_owned)
                .collect();

            (name.clone(), kept)
        })
        .collect();

    Some(NxGraph { targets, deps })
}

/// Which projects to start from.
#[derive(Debug, Clone, Default)]
pub(crate) struct OrderOptions {
    /// Start from these projects; their dependencies come first unless `only`. None: every project with the target.
    pub(crate) projects: Option<Vec<String>>,
    /// Leave out the dependencies of the named projects.
    pub(crate) only: bool,
}

/// The projects to run and the named ones that cannot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Order {
    /// Dependencies first; ties keep alphabetical order, so the order is stable.
    pub(crate) projects: Vec<String>,
    /// Named projects the graph does not know, or that have no such target.
    pub(crate) unknown: Vec<String>,
}

/// Every selected project below `from`, walking through projects that have no `target`.
fn select(
    graph: &NxGraph,
    target: &str,
    from: &[&String],
    stop_at_named: bool,
) -> BTreeSet<String> {
    let mut selected = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut stack: Vec<&str> = from.iter().rev().map(|name| name.as_str()).collect();

    while let Some(project) = stack.pop() {
        if !seen.insert(project) {
            continue;
        }
        if graph.has(project, target) {
            selected.insert(project.to_owned());
        }
        if !stop_at_named {
            stack.extend(graph.deps_of(project).iter().rev().map(String::as_str));
        }
    }

    selected
}

/// The selected projects `project` depends on, through projects without the target.
fn reach<'graph>(
    graph: &'graph NxGraph,
    selected: &BTreeSet<String>,
    project: &str,
) -> BTreeSet<&'graph str> {
    let mut found = BTreeSet::new();
    let mut via = BTreeSet::new();
    let mut stack: Vec<&str> = vec![project];

    while let Some(here) = stack.pop() {
        for dep in graph.deps_of(here) {
            if !via.insert(dep.as_str()) {
                continue;
            }
            if selected.contains(dep) {
                found.insert(dep.as_str());
            } else {
                stack.push(dep);
            }
        }
    }

    found
}

/// Projects with `target`, dependencies first: Kahn's algorithm over the selected set, alphabetical among the ready ones. A cycle's members go last.
pub(crate) fn build_order(graph: &NxGraph, target: &str, options: &OrderOptions) -> Order {
    let named = options.projects.as_deref();
    let unknown = named
        .into_iter()
        .flatten()
        .filter(|project| !graph.has(project, target))
        .cloned()
        .collect();
    let all: Vec<&String> = graph.targets.keys().collect();
    let start: Vec<&String> = named
        .map_or_else(|| all.clone(), |list| list.iter().collect())
        .into_iter()
        .filter(|project| graph.has(project, target))
        .collect();
    let selected = select(graph, target, &start, options.only && named.is_some());
    let need: BTreeMap<&str, BTreeSet<&str>> = selected
        .iter()
        .map(|project| (project.as_str(), reach(graph, &selected, project)))
        .collect();
    let mut done: BTreeSet<&str> = BTreeSet::new();
    let mut projects = Vec::with_capacity(selected.len());

    while projects.len() < selected.len() {
        let waiting = selected
            .iter()
            .map(String::as_str)
            .filter(|project| !done.contains(project));
        let ready = waiting.clone().find(|project| {
            need.get(project)
                .is_some_and(|deps| deps.iter().all(|dep| done.contains(dep)))
        });
        let Some(next) = ready.or_else(|| waiting.clone().next()) else {
            break;
        };

        done.insert(next);
        projects.push(next.to_owned());
    }

    Order { projects, unknown }
}

/// What `--graph-build` takes besides the target.
#[derive(Debug, Clone)]
pub(crate) struct GraphBuild {
    pub(crate) target: String,
    pub(crate) order: OrderOptions,
    /// Only projects affected since `base`.
    pub(crate) affected: bool,
    pub(crate) base: Option<String>,
    /// Where `nx graph --file` writes.
    pub(crate) graph_file: PathBuf,
    /// Where `nx show projects --affected --json` prints.
    pub(crate) affected_file: PathBuf,
}

/// The step runner could not run the command natively: TypeScript runs the whole command instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Fallback;

/// What a graph build runs and reads.
pub(crate) trait Steps {
    /// Run one command as its own check, its stdout to `stdout` when given; its exit code.
    ///
    /// # Errors
    /// [`Fallback`] when native code cannot run the check.
    fn step(&self, cmd: &[String], stdout: Option<&Path>) -> Result<i32, Fallback>;
    /// The JSON in `file`, when it parses.
    fn read(&self, file: &Path) -> Option<Value>;
    fn remove(&self, file: &Path);
    /// One line for stderr.
    fn log(&self, line: &str);
}

fn say(steps: &dyn Steps, line: &str) {
    steps.log(&format!("overbridge check --graph-build: {line}"));
}

/// The projects `--affected` leaves to run, or the exit code to stop with.
fn affected_projects(
    build: &GraphBuild,
    graph: &NxGraph,
    steps: &dyn Steps,
) -> Result<Result<Vec<String>, i32>, Fallback> {
    let file = &build.affected_file;
    let mut cmd: Vec<String> = ["nx", "show", "projects", "--affected"]
        .map(str::to_owned)
        .into();

    if let Some(base) = build.base.as_deref().filter(|base| !base.is_empty()) {
        cmd.push(format!("--base={base}"));
    }
    cmd.push(format!("--with-target={}", build.target));
    cmd.push("--json".to_owned());
    let code = steps.step(&cmd, Some(file))?;
    let listed = if code == 0 { steps.read(file) } else { None };

    steps.remove(file);
    if code != 0 {
        say(
            steps,
            &format!("could not list the affected projects (exit {code})"),
        );

        return Ok(Err(code));
    }
    let Some(Value::Array(listed)) = listed else {
        say(
            steps,
            "`nx show projects --affected --json` did not print a list of projects",
        );

        return Ok(Err(1));
    };
    let named = build.order.projects.as_deref();
    let missing: Vec<&str> = named
        .into_iter()
        .flatten()
        .filter(|project| !graph.has(project, &build.target))
        .map(String::as_str)
        .collect();

    if !missing.is_empty() {
        say(
            steps,
            &format!("no {} target on {}", build.target, missing.join(", ")),
        );

        return Ok(Err(1));
    }
    let affected = listed
        .iter()
        .filter_map(Value::as_str)
        .filter(|project| graph.has(project, &build.target))
        .filter(|project| named.is_none_or(|list| list.iter().any(|name| name == project)))
        .map(str::to_owned)
        .collect();

    Ok(Ok(affected))
}

/// Runs `target` for each project in order, one check each, stopping at the first failure.
fn run_order(target: &str, projects: &[String], steps: &dyn Steps) -> Result<i32, Fallback> {
    let count = projects.len();

    say(
        steps,
        &format!(
            "{count} {target} runs, one at a time, dependencies first: {}",
            projects.join(" -> ")
        ),
    );
    for (at, project) in projects.iter().enumerate() {
        let word = format!("{project}:{target}");

        say(
            steps,
            &format!("[{}/{count}] nx run {word}", at.saturating_add(1)),
        );
        let code = steps.step(&["nx".to_owned(), "run".to_owned(), word], None)?;

        if code != 0 {
            let later = count.saturating_sub(at).saturating_sub(1);

            say(
                steps,
                &format!(
                    "stopped at {project}:{target} (exit {code}); {later} later projects not run"
                ),
            );

            return Ok(code);
        }
    }

    Ok(0)
}

/// Read the graph (one check), then run each project's target (one check each), stopping at the first failure. Returns the exit code.
///
/// # Errors
/// [`Fallback`] when the first check cannot run natively.
pub(crate) fn graph_build(build: &GraphBuild, steps: &dyn Steps) -> Result<i32, Fallback> {
    let file = build.graph_file.display();
    let graph_cmd = vec![
        "nx".to_owned(),
        "graph".to_owned(),
        format!("--file={file}"),
    ];
    let code = steps.step(&graph_cmd, None)?;

    if code != 0 {
        say(
            steps,
            &format!(
                "could not read the project graph (`{}` exited {code})",
                graph_cmd.join(" ")
            ),
        );

        return Ok(code);
    }
    let raw = steps.read(&build.graph_file);

    steps.remove(&build.graph_file);
    let Some(graph) = raw.as_ref().and_then(parse_nx_graph) else {
        say(steps, &format!("{file} is not an nx graph file"));

        return Ok(1);
    };
    let mut options = build.order.clone();

    if build.affected {
        match affected_projects(build, &graph, steps)? {
            Ok(projects) => options.projects = Some(projects),
            Err(code) => return Ok(code),
        }
    }
    let order = build_order(&graph, &build.target, &options);

    if !order.unknown.is_empty() {
        say(
            steps,
            &format!("no {} target on {}", build.target, order.unknown.join(", ")),
        );

        return Ok(1);
    }
    if order.projects.is_empty() {
        let among = if build.affected {
            " among the affected ones"
        } else {
            ""
        };

        say(
            steps,
            &format!(
                "no project has a {} target{among}; nothing to run",
                build.target
            ),
        );

        return Ok(0);
    }

    run_order(&build.target, &order.projects, steps)
}
