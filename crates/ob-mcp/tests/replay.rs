//! The recorded transcripts in `proto/fixtures/mcp` (made by the TypeScript server with a fake CLI) replayed through this one:
//! every reply must match in value and in key order, which is what the wire carries.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test code: a panic is the failure"
)]

use ob_mcp::exec::FileSpill;
use ob_mcp::json::Json;
use ob_mcp::server::{Request, Who};
use ob_mcp::table::Table;
use ob_mcp::{Exec, Ran, Server};
use ob_testkit::{fixture, temp_dir};
use pretty_assertions::assert_eq;
use regress::Regex;

#[derive(Debug)]
struct Fake(Option<Ran>);

impl Exec for Fake {
    fn run(&self, argv: &[String]) -> Ran {
        self.0.clone().unwrap_or_else(|| Ran {
            code: 0,
            stdout: Json::object([(
                "argv",
                Json::Arr(argv.iter().map(|arg| Json::from(arg.as_str())).collect()),
            )])
            .stringify(),
            stderr: String::new(),
        })
    }
}

fn text(value: &Json, key: &str) -> String {
    value
        .get(key)
        .and_then(Json::as_str)
        .map_or_else(String::new, String::from)
}

fn fake_of(case: &Json) -> Option<Ran> {
    let err = case.get("exec")?;
    let code = match err.get("code") {
        Some(Json::Num(num)) => format!("{num}").parse().unwrap_or(0),
        _ => 0,
    };

    Some(Ran {
        code,
        stdout: text(err, "stdout"),
        stderr: text(err, "stderr"),
    })
}

/// Reply text with the spill folder and generated ids normalised, as the recorder did.
fn normalised(reply: &Json, tmp: &str) -> String {
    let uuid = Regex::new("[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}").unwrap();
    let json = reply.stringify();
    let mut out = String::new();
    let mut last = 0;

    for module in uuid.find_iter(&json) {
        out.push_str(json.get(last..module.start()).unwrap_or_default());
        out.push_str("<uuid>");
        last = module.end();
    }

    out.push_str(json.get(last..).unwrap_or_default());
    // the fixture's path separators are JSON-escaped like any other text
    out.replace(
        &Json::from(tmp).stringify().trim_matches('"').to_owned(),
        "<tmp>",
    )
}

fn replay(case: &Json) -> (Vec<String>, Vec<String>, String) {
    let name = text(case, "name");
    let who = if text(case, "who") == "orchestrator" {
        Who::Orchestrator
    } else {
        Who::Workspace
    };
    let tmp = temp_dir().unwrap();
    let tmp_text = tmp.path().to_string_lossy().into_owned();
    let server = Server::new(
        Table::embedded().unwrap(),
        Box::new(Fake(fake_of(case))),
        Box::new(FileSpill::new(tmp.path().to_path_buf())),
    );
    let Some(Json::Arr(requests)) = case.get("requests") else {
        panic!("{name}: requests")
    };
    let Some(Json::Arr(expect)) = case.get("expect") else {
        panic!("{name}: expect")
    };

    let got: Vec<String> = requests
        .iter()
        .filter_map(|row| server.handle(who, &Request::from_json(row).unwrap()))
        .map(|row| normalised(&row, &tmp_text))
        .collect();

    (got, expect.iter().map(Json::stringify).collect(), name)
}

/// Both texts from the first character where they part, cut short: whole replies can be 30 000 characters.
fn first_difference(got: &str, want: &str) -> String {
    let at = got
        .chars()
        .zip(want.chars())
        .take_while(|(arg, byte)| arg == byte)
        .count();
    let from = at.saturating_sub(40);
    let show = |string: &str| string.chars().skip(from).take(160).collect::<String>();

    format!(
        "  at char {at}\n  got:  {}\n  want: {}",
        show(got),
        show(want)
    )
}

#[test]
fn every_recorded_transcript_replays_identically() {
    let dir = fixture("mcp");
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|err| err.unwrap().path())
        .collect();
    names.sort();
    assert!(names.len() >= 25, "mcp fixtures: {}", names.len());

    let mut failures: Vec<String> = Vec::new();

    for path in names {
        let case = Json::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let (got, want, name) = replay(&case);
        assert_eq!(got.len(), want.len(), "{name}: reply count");

        for (index, (group, work)) in got.iter().zip(&want).enumerate() {
            if group != work {
                failures.push(format!(
                    "{name} reply {index}:\n{}",
                    first_difference(group, work)
                ));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "{} replies differ:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}
