//! `graph.rs` over the cases in `tests/graph/cases.json`, recorded from `src/graph-build.ts` (`parseNxGraph`, `buildOrder`, `graphBuild`).

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use pretty_assertions::assert_eq;
use serde_json::{Value, json};

use super::{
    Fallback, GraphBuild, NxGraph, OrderOptions, Steps, build_order, graph_build, parse_nx_graph,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Why a recorded case cannot be read.
#[derive(Debug, thiserror::Error)]
enum CaseError {
    #[error("no {key} in {value}")]
    Missing { key: String, value: String },
    #[error("{0} is not text")]
    NotText(String),
    #[error("the graph of the case does not parse")]
    Graph,
    #[error(transparent)]
    Read(#[from] std::io::Error),
    #[error(transparent)]
    Parse(#[from] serde_json::Error),
    #[error("the run fell back to TypeScript")]
    FellBack,
}

fn cases() -> Result<Value, CaseError> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/graph/cases.json");

    Ok(serde_json::from_str(&std::fs::read_to_string(path)?)?)
}

fn field<'doc>(value: &'doc Value, key: &str) -> Result<&'doc Value, CaseError> {
    value.get(key).ok_or_else(|| CaseError::Missing {
        key: key.to_owned(),
        value: value.to_string(),
    })
}

fn text(value: &Value, key: &str) -> Result<String, CaseError> {
    field(value, key)?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| CaseError::NotText(key.to_owned()))
}

fn words(value: &Value) -> Option<Vec<String>> {
    value.as_array().map(|list| {
        list.iter()
            .filter_map(|word| word.as_str().map(str::to_owned))
            .collect()
    })
}

fn options_of(value: &Value) -> OrderOptions {
    OrderOptions {
        projects: value.get("projects").and_then(words),
        only: value.get("only").and_then(Value::as_bool).unwrap_or(false),
    }
}

fn shown(graph: &NxGraph) -> Value {
    json!({ "targets": graph.targets, "deps": graph.deps })
}

#[test]
fn parses_what_typescript_parses() -> TestResult {
    for case in field(&cases()?, "parses")?.as_array().into_iter().flatten() {
        let got = parse_nx_graph(field(case, "raw")?).map_or(Value::Null, |graph| shown(&graph));

        assert_eq!(got, *field(case, "out")?, "{}", field(case, "raw")?);
    }

    Ok(())
}

#[test]
fn orders_what_typescript_orders() -> TestResult {
    let all = cases()?;
    let graphs = field(&all, "graphs")?;

    for case in field(&all, "orders")?.as_array().into_iter().flatten() {
        let name = text(case, "graph")?;
        let target = text(case, "target")?;
        let graph = parse_nx_graph(field(graphs, &name)?).ok_or(CaseError::Graph)?;
        let order = build_order(&graph, &target, &options_of(field(case, "options")?));
        let got = json!({ "projects": order.projects, "unknown": order.unknown });

        assert_eq!(
            got,
            *field(case, "out")?,
            "{name} {target} {}",
            field(case, "options")?
        );
    }

    Ok(())
}

struct Script {
    codes: Vec<i64>,
    graph: Value,
    affected: Value,
    next: Cell<usize>,
    calls: RefCell<Vec<Value>>,
    logs: RefCell<Vec<String>>,
}

impl Steps for Script {
    fn step(&self, cmd: &[String], stdout: Option<&Path>) -> Result<i32, Fallback> {
        let at = self.next.get();

        self.next.set(at.saturating_add(1));
        self.calls.borrow_mut().push(json!({
            "cmd": cmd,
            "stdout": stdout.map(|file| file.display().to_string()),
        }));

        Ok(self
            .codes
            .get(at)
            .and_then(|code| i32::try_from(*code).ok())
            .unwrap_or(0))
    }

    fn read(&self, file: &Path) -> Option<Value> {
        let found = if file == Path::new("/t/g.json") {
            &self.graph
        } else {
            &self.affected
        };

        (!found.is_null()).then(|| found.clone())
    }

    fn remove(&self, _file: &Path) {}

    fn log(&self, line: &str) {
        self.logs.borrow_mut().push(line.to_owned());
    }
}

#[test]
fn runs_what_typescript_runs() -> TestResult {
    let all = cases()?;
    let graphs = field(&all, "graphs")?;

    for case in field(&all, "runs")?.as_array().into_iter().flatten() {
        let name = text(case, "name")?;
        let opts = field(case, "opts")?;
        let build = GraphBuild {
            target: text(opts, "target")?,
            order: options_of(opts),
            affected: opts
                .get("affected")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            base: opts.get("base").and_then(Value::as_str).map(str::to_owned),
            graph_file: PathBuf::from("/t/g.json"),
            affected_file: PathBuf::from("/t/a.json"),
        };
        let script = Script {
            codes: field(case, "codes")?
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_i64)
                .collect(),
            graph: graphs
                .get(text(case, "graph")?)
                .cloned()
                .unwrap_or_else(|| json!({ "nope": 1 })),
            affected: field(case, "affected")?.clone(),
            next: Cell::new(0),
            calls: RefCell::new(Vec::new()),
            logs: RefCell::new(Vec::new()),
        };
        let code = graph_build(&build, &script)
            .ok()
            .ok_or(CaseError::FellBack)?;
        let got =
            json!({ "code": code, "calls": *script.calls.borrow(), "logs": *script.logs.borrow() });

        assert_eq!(got, *field(case, "out")?, "{name}");
    }

    Ok(())
}
