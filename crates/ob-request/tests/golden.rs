//! The store against the files in `tests/golden`, byte for byte.

use std::fs;
use std::path::PathBuf;

use ob_request::{Identity, Kind, Limits, NewRequest, Refusal, Status, Store};
use pretty_assertions::assert_eq;
use serde_json::Value;

type Outcome = Result<(), Box<dyn std::error::Error>>;

fn golden(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name)
}

fn text(name: &str) -> Result<String, std::io::Error> {
    fs::read_to_string(golden(name))
}

const LIMITS: Limits = Limits {
    max_pending: 3,
    expiry_ms: 600_000,
    max_per_hour: 20,
};

fn store_with(
    files: &[(&str, &str)],
) -> Result<(tempfile::TempDir, Store), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let requests = dir.path().join("requests");

    fs::create_dir_all(&requests)?;

    for (id, name) in files {
        fs::copy(golden(name), requests.join(format!("{id}.json")))?;
    }

    let store = Store::new(dir.path());

    Ok((dir, store))
}

#[test]
fn files_the_typescript_store_wrote_read_back() -> Outcome {
    let (_dir, store) = store_with(&[
        ("68ee2b037f257fac4f9efaa8508a46d0", "permission.json"),
        ("b82e6ce62bafd6ac5e78b1f69d6cbd89", "plain.json"),
    ])?;
    let permission = store
        .read("68ee2b037f257fac4f9efaa8508a46d0")
        .ok_or("permission.json did not read")?;
    let plain = store
        .read("b82e6ce62bafd6ac5e78b1f69d6cbd89")
        .ok_or("plain.json did not read")?;

    assert_eq!(permission.kind, Some(Kind::Permission));
    assert_eq!(permission.argv, ["Bash", "echo é \u{1}"]);
    assert_eq!(permission.session.as_deref(), Some("s1"));
    assert_eq!(plain.kind, None);
    assert_eq!(plain.why, "see state   now");
    assert_eq!(
        store
            .list()
            .iter()
            .map(|record| record.id.as_str())
            .collect::<Vec<_>>(),
        [
            "b82e6ce62bafd6ac5e78b1f69d6cbd89",
            "68ee2b037f257fac4f9efaa8508a46d0"
        ]
    );

    Ok(())
}

#[test]
fn a_changed_file_is_not_trusted() -> Outcome {
    let (dir, store) = store_with(&[("68ee2b037f257fac4f9efaa8508a46d0", "permission.json")])?;
    let path = dir
        .path()
        .join("requests/68ee2b037f257fac4f9efaa8508a46d0.json");

    fs::write(
        &path,
        text("permission.json")?.replace("\"cwd\": \"/w/repo\"", "\"cwd\": \"/elsewhere\""),
    )?;

    assert_eq!(store.read("68ee2b037f257fac4f9efaa8508a46d0"), None);

    Ok(())
}

#[test]
fn a_record_serialises_to_the_typescript_text() -> Outcome {
    for (id, name) in [
        ("68ee2b037f257fac4f9efaa8508a46d0", "permission.json"),
        ("b82e6ce62bafd6ac5e78b1f69d6cbd89", "plain.json"),
    ] {
        let (_dir, store) = store_with(&[(id, name)])?;
        let record = store.read(id).ok_or("did not read")?;

        assert_eq!(record.to_file(), text(name)?);
    }

    Ok(())
}

#[test]
fn a_rewrite_keeps_the_agents_claims() -> Outcome {
    let (dir, store) = store_with(&[("b82e6ce62bafd6ac5e78b1f69d6cbd89", "plain.json")])?;
    let path = dir
        .path()
        .join("requests/b82e6ce62bafd6ac5e78b1f69d6cbd89.json");
    let mut raw: Value = serde_json::from_str(&text("plain.json")?)?;
    raw["reaches"] = "staging".into();
    raw["undo"] = "no".into();
    fs::write(&path, raw.to_string())?;
    let record = store
        .read("b82e6ce62bafd6ac5e78b1f69d6cbd89")
        .ok_or("did not read")?;
    let written: Value = serde_json::from_str(&record.to_file())?;

    assert_eq!(
        [&written["reaches"], &written["undo"]],
        [&Value::from("staging"), &Value::from("no")]
    );

    Ok(())
}

#[test]
fn digests_match_the_typescript_ones() -> Outcome {
    let raw: Value = serde_json::from_str(&text("digests.json")?)?;
    let base = &raw["base"];
    let id = base["id"].as_str().ok_or("id")?;
    let cwd = base["cwd"].as_str().ok_or("cwd")?;
    let ws = base["ws"].as_str().ok_or("ws")?;
    let timeout = base["timeoutMs"].as_u64().ok_or("timeoutMs")?;

    for case in raw["cases"].as_array().ok_or("cases")? {
        let argv: Vec<String> = serde_json::from_value(case["argv"].clone())?;

        assert_eq!(
            ob_request::argv_key(&argv),
            case["argvKey"].as_str().ok_or("argvKey")?,
            "key of {argv:?}"
        );
        assert_eq!(
            ob_request::digest_of(&Identity {
                id,
                argv: &argv,
                cwd,
                ws,
                timeout_ms: timeout,
                kind: None
            }),
            case["digest"].as_str().ok_or("digest")?,
            "digest of {argv:?}"
        );
        assert_eq!(
            ob_request::digest_of(&Identity {
                id,
                argv: &argv,
                cwd,
                ws,
                timeout_ms: timeout,
                kind: Some(Kind::Permission)
            }),
            case["permissionDigest"]
                .as_str()
                .ok_or("permissionDigest")?,
            "permission digest of {argv:?}"
        );
    }

    Ok(())
}

fn permission(argv: &[&str], ws: &str) -> NewRequest {
    NewRequest {
        argv: argv.iter().map(|item| (*item).to_owned()).collect(),
        cwd: "/w/repo".to_owned(),
        ws: ws.to_owned(),
        session: Some("s1".to_owned()),
        turn: Some("t1".to_owned()),
        why: String::new(),
        tainted: true,
        taint: vec!["no hook record of this turn, so it is treated as tainted".to_owned()],
        timeout_ms: 300_000,
        manual: false,
        kind: Some(Kind::Permission),
    }
}

#[test]
fn create_writes_what_the_typescript_store_writes() -> Outcome {
    let dir = tempfile::tempdir()?;
    let store = Store::new(dir.path());
    let first = store.create(
        &permission(&["Bash", "echo é \u{1}"], "w"),
        "68ee2b037f257fac4f9efaa8508a46d0",
        &LIMITS,
        1_700_000_000_000,
    )?;
    let mut plain = permission(&["git", "status"], "w");

    plain.kind = None;
    plain.session = None;
    plain.turn = None;
    plain.tainted = false;
    plain.taint = Vec::new();
    plain.why = "see state\n  now".to_owned();
    plain.timeout_ms = 120_000;

    let second = store.create(
        &plain,
        "b82e6ce62bafd6ac5e78b1f69d6cbd89",
        &LIMITS,
        1_700_000_001_000,
    )?;

    assert_eq!(
        fs::read_to_string(
            dir.path()
                .join("requests/68ee2b037f257fac4f9efaa8508a46d0.json")
        )?,
        text("permission.json")?
    );
    assert_eq!(
        fs::read_to_string(
            dir.path()
                .join("requests/b82e6ce62bafd6ac5e78b1f69d6cbd89.json")
        )?,
        text("plain.json")?
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("requests/audit.jsonl"))?,
        text("audit.jsonl")?
    );
    assert_eq!(
        (first.status, second.status),
        (Status::Pending, Status::Pending)
    );

    Ok(())
}

#[test]
fn a_prompt_is_never_refused_but_a_command_is_capped() -> Outcome {
    let dir = tempfile::tempdir()?;
    let store = Store::new(dir.path());
    let tight = Limits {
        max_pending: 1,
        ..LIMITS
    };

    for index in 0..3 {
        store.create(
            &permission(&["Bash", &format!("echo {index}")], "w"),
            &ob_request::random_id()?,
            &tight,
            1_000,
        )?;
    }

    let mut command = permission(&["git", "status"], "w");

    command.kind = None;
    store.create(&command, &ob_request::random_id()?, &tight, 1_000)?;

    let refused = store.create(&command, &ob_request::random_id()?, &tight, 1_001);

    let Err(Refusal::Limit(reason)) = refused else {
        return Err(format!("expected a limit refusal, got {refused:?}").into());
    };

    assert_eq!(
        reason,
        "this workspace already has 1 pending requests. Wait for the user to decide them."
    );

    Ok(())
}
