use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::json;

use super::*;

const HIGH: &str = "\u{f0737}";
const NORMAL: &str = "\u{f070b}";
const LOW: &str = "\u{f072e}";

fn long() -> String {
    format!("echo héllo wörld {}", "x".repeat(600))
}

fn cut_long() -> String {
    format!("echo héllo wörld {}", "x".repeat(483))
}

#[rstest]
#[case("nx run web:test --skip-nx-cache", "nx run web:test --skip-nx-cache")]
#[case("  API_TOKEN=abc123  just   check ", "API_TOKEN=*** just check")]
#[case(
    "curl -H 'Authorization: Bearer abcdef' https://me:pw@host/x?token=zzz&a=1",
    "curl -H *** https://***@host/x?token=***&a=1"
)]
#[case(
    "tool --api-key sk123 --name=x -u bob:secret",
    "tool --api-key *** --name=x -u ***"
)]
#[case(
    "bash -c \"FOO=bar cargo clippy -p ob-check\"",
    "bash -c \"FOO=*** cargo clippy -p ob-check\""
)]
#[case(
    "cd /x && just --justfile ci.just build",
    "cd /x && just --justfile ci.just build"
)]
fn redacts(#[case] command: &str, #[case] want: &str) {
    assert_eq!(redact_command(command), want);
}

#[test]
fn redaction_is_cut_at_500_code_units() {
    assert_eq!(redact_command(&long()), cut_long());
}

#[rstest]
#[case("nx run web:test --skip-nx-cache", "nx run", "run", CommandClass::Test)]
#[case(
    "  API_TOKEN=abc123  just   check ",
    "just check",
    "check",
    CommandClass::Other
)]
#[case("curl -H x", "curl", "curl", CommandClass::Other)]
#[case(
    "bash -c \"FOO=bar cargo clippy -p ob-check\"",
    "bash",
    "bash",
    CommandClass::Lint
)]
#[case(
    "cargo test -p ob-check record",
    "cargo test",
    "cargo test",
    CommandClass::Test
)]
#[case("bun run lint", "bun run lint", "lint", CommandClass::Lint)]
#[case(
    "vitest run src/a.ts",
    "vitest run src/a.ts",
    "vitest run src/a.ts",
    CommandClass::Test
)]
#[case(
    "cd /x && just --justfile ci.just build",
    "cd /x && just",
    "build",
    CommandClass::Build
)]
fn describes_commands(
    #[case] command: &str,
    #[case] label: &str,
    #[case] group: &str,
    #[case] cls: CommandClass,
) {
    assert_eq!(command_label(command), label);
    assert_eq!(command_group(command), group);
    assert_eq!(classify_command(command), cls);
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a test builder: each flag is one independent fact"
)]
fn ticket(command: &str, heavy: bool, hold: bool) -> Ticket {
    Ticket {
        pid: 1,
        ws: "w s".to_owned(),
        repo: "overbridge".to_owned(),
        command: command.to_owned(),
        queued_at_ms: 1000,
        priority: None,
        rank: None,
        icon: None,
        heavy: heavy.then_some(true),
        run_pid: None,
        running_since_ms: None,
        hold: hold.then(|| ob_checkq::ticket::TicketHold {
            stamp: "s".to_owned(),
            pass_dir: "p".to_owned(),
        }),
    }
}

const CMD: &str = "cargo test -p ob-check record";

#[test]
fn appends_the_bytes_the_typescript_writer_wrote() {
    let dir = tempfile::tempdir().unwrap();
    let history = dir.path().join("history");
    let ran = ticket(CMD, true, false);
    let held = ticket(CMD, false, true);
    let plain = ticket(CMD, false, false);
    let waits = WaitsMs::from([(WaitCause::Load, 1500), (WaitCause::Queue, 500)]);
    let cpu = WaitsMs::from([(WaitCause::Cpu, 7)]);
    let none = WaitsMs::new();
    let runs = [
        Run {
            ticket: &ran,
            started_ms: 5000,
            ended_ms: Some(9000),
            exit: 0,
            waits_ms: &waits,
            ended: Ended::Exited {
                nx: None,
                limit_seconds: Some(120),
            },
        },
        Run {
            ticket: &held,
            started_ms: 5000,
            ended_ms: None,
            exit: 143,
            waits_ms: &cpu,
            ended: Ended::Killed,
        },
        Run {
            ticket: &plain,
            started_ms: 2000,
            ended_ms: Some(2500),
            exit: 1,
            waits_ms: &none,
            ended: Ended::Exited {
                nx: None,
                limit_seconds: None,
            },
        },
    ];

    for run in &runs {
        record_run(&history, run).unwrap();
    }

    let want = concat!(
        r#"{"kind":"check","at":9000,"repo":"overbridge","command":"cargo test","full":"cargo test -p ob-check record","group":"cargo test","cls":"test","queuedMs":4000,"runMs":4000,"exit":0,"limitS":120,"waitsMs":{"queue":500,"load":1500,"overhead":2000},"heavy":true}"#,
        "\n",
        r#"{"kind":"check","at":5000,"repo":"overbridge","command":"cargo test","full":"cargo test -p ob-check record","group":"cargo test","cls":"test","queuedMs":4000,"runMs":0,"exit":143,"killed":true,"waitsMs":{"cpu":7,"detached":3993}}"#,
        "\n",
        r#"{"kind":"check","at":2500,"repo":"overbridge","command":"cargo test","full":"cargo test -p ob-check record","group":"cargo test","cls":"test","queuedMs":1000,"runMs":500,"exit":1,"waitsMs":{"overhead":1000}}"#,
        "\n",
    );

    assert_eq!(fs::read_to_string(history.join("w_s.jsonl")).unwrap(), want);
}

#[test]
fn a_full_file_is_cut_to_its_newest_half() {
    let dir = tempfile::tempdir().unwrap();

    for count in 0..5 {
        append_line(dir.path(), "ws", &json!({ "n": count }), 24).unwrap();
    }

    assert_eq!(
        fs::read_to_string(dir.path().join("ws.jsonl")).unwrap(),
        "{\"n\":2}\n{\"n\":3}\n{\"n\":4}\n"
    );
}

#[rstest]
#[case(&[(WaitCause::Load, 5)], 3, WaitCause::Overhead, &[(WaitCause::Load, 5)])]
#[case(&[(WaitCause::Load, 5)], 12, WaitCause::Detached, &[(WaitCause::Load, 5), (WaitCause::Detached, 7)])]
#[case(&[], 0, WaitCause::Overhead, &[])]
#[case(&[], -4, WaitCause::Overhead, &[])]
fn waits_get_the_remainder(
    #[case] have: &[(WaitCause, u64)],
    #[case] queued: i64,
    #[case] cause: WaitCause,
    #[case] want: &[(WaitCause, u64)],
) {
    let have: WaitsMs = have.iter().copied().collect();
    let want: WaitsMs = want.iter().copied().collect();

    assert_eq!(with_remainder(&have, queued, cause), want);
}

fn config(rules: &Value, priority: Option<&str>) -> Value {
    let mut queue = json!({
        "classes": [
            { "name": "high", "icon": HIGH },
            { "name": "normal", "icon": NORMAL, "default": true },
            { "name": "low", "icon": LOW, "background": true },
        ],
        "priorityRules": rules,
    });

    if let Some(pred) = priority {
        queue["priority"] = json!(pred);
    }

    json!({ "checkQueue": queue })
}

fn rules() -> Value {
    json!([
        { "priority": "high", "branch": "^fix/" },
        { "priority": "low", "item": "^9" },
        { "priority": "low", "label": "slow" },
    ])
}

fn class(name: &str, rank: u32, icon: &str) -> Class {
    Class {
        name: name.to_owned(),
        rank,
        icon: icon.to_owned(),
    }
}

#[rstest]
#[case(json!([]), Some("low"), ClaimFacts::default(), class("low", 2, LOW))]
#[case(json!([]), None, ClaimFacts::default(), class("normal", 1, NORMAL))]
#[case(rules(), None, ClaimFacts { branch: Some("fix/1-a".into()), ..ClaimFacts::default() }, class("high", 0, HIGH))]
#[case(rules(), None, ClaimFacts { branch: Some("feat/9".into()), item: Some("9".into()), ..ClaimFacts::default() }, class("low", 2, LOW))]
#[case(rules(), None, ClaimFacts { labels: vec!["a".into(), "slow".into()], ..ClaimFacts::default() }, class("low", 2, LOW))]
#[case(rules(), None, ClaimFacts::default(), class("normal", 1, NORMAL))]
#[case(json!([]), Some("nope"), ClaimFacts::default(), class("normal", 1, NORMAL))]
fn queue_classes(
    #[case] rules: Value,
    #[case] priority: Option<&str>,
    #[case] facts: ClaimFacts,
    #[case] want: Class,
) {
    assert_eq!(queue_class(&config(&rules, priority), &facts), want);
}

#[test]
fn a_workspace_takes_its_highest_claim() {
    let low = config(&json!([]), Some("low"));
    let high = config(&json!([]), Some("high"));
    let claim = |config| ClaimContext {
        config,
        branch: None,
        item: None,
        repo: None,
    };

    assert_eq!(workspace_class(&[], &|_, _| None), None);
    assert_eq!(
        workspace_class(&[claim(&low), claim(&high), claim(&low)], &|_, _| None),
        Some(class("high", 0, HIGH))
    );
}

#[test]
fn type_and_label_rules_look_the_item_up() {
    let cfg = config(&json!([{ "priority": "high", "type": "^Story$" }]), None);
    let claim = ClaimContext {
        config: &cfg,
        branch: Some("feat/7-x".to_owned()),
        item: Some("7".to_owned()),
        repo: Some("app".to_owned()),
    };
    let story = |repo: &str, item: &str| {
        (repo == "app" && item == "7").then(|| ItemFacts {
            kind: Some("Story".to_owned()),
            labels: vec![],
        })
    };

    assert_eq!(claim_class(&claim, &story), class("high", 0, HIGH));
    assert_eq!(
        claim_class(&claim, &|_, _| None),
        class("normal", 1, NORMAL)
    );
}
