use std::cell::RefCell;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use tempfile::TempDir;

use super::{ExecInput, RequestEnv, RunCtx, Watch};
use crate::store::{Finished, Limits, Record, Status, digest_of};
use ob_request::argv_key;

pub(crate) const NOW: i64 = 1_800_000_000_000;
pub(crate) const ID: &str = "0e1bb5907c140f1bd29db31b0a160e1c";

pub(crate) struct Rig {
    pub(crate) root: PathBuf,
    pub(crate) bin: PathBuf,
    pub(crate) meta: PathBuf,
    pub(crate) calls: RefCell<Vec<(String, Vec<String>, RequestEnv)>>,
    pub(crate) _held: [TempDir; 3],
}

pub(crate) fn rig() -> Rig {
    let held = [(); 3].map(|()| tempfile::tempdir().expect("temp dir"));
    let [root, bin, meta] = [0, 1, 2].map(|at| {
        held.get(at)
            .expect("folder")
            .path()
            .canonicalize()
            .expect("canonical")
    });

    fs::create_dir_all(root.join("w1/repo")).expect("workspace folder");
    let tool = bin.join("tool");

    fs::write(&tool, "#!/bin/sh\n").expect("tool");
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).expect("executable");

    Rig {
        root,
        bin,
        meta,
        calls: RefCell::new(Vec::new()),
        _held: held,
    }
}

pub(crate) fn finished(exit: Option<i64>, output: &str) -> Finished {
    Finished {
        exit,
        timed_out: false,
        truncated: false,
        output: output.to_owned(),
        ms: 7,
        signal: None,
    }
}

/// Its spawn records the input and returns `result`.
pub(crate) fn with_runner<Out>(
    rig: &Rig,
    result: &Finished,
    then: impl FnOnce(&RunCtx<'_>) -> Out,
) -> Out {
    with_allowed(rig, result, &[], then)
}

/// `allow` is the root config's `request.allow`.
pub(crate) fn with_allowed<Out>(
    rig: &Rig,
    result: &Finished,
    allow: &[Vec<String>],
    then: impl FnOnce(&RunCtx<'_>) -> Out,
) -> Out {
    let path = rig.bin.to_string_lossy().into_owned();
    let lookup = |name: &str| match name {
        "PATH" => Some(path.clone()),
        "HOME" => Some("/home/me".to_owned()),
        "SECRET_TOKEN" => Some("leak".to_owned()),
        "DISPLAY" => Some(":0".to_owned()),
        _ => None,
    };
    let real = |text: &str| {
        ob_guard::paths::real_path(Path::new(text))
            .to_string_lossy()
            .into_owned()
    };
    let spawn = |input: &ExecInput, watch: Watch<'_>| {
        watch(&result.output);
        rig.calls
            .borrow_mut()
            .push((input.name.clone(), input.args.clone(), input.env.clone()));

        result.clone()
    };
    let no_keys = |_: &str, _: &str, _: &RequestEnv| Vec::new();
    let root = rig.root.to_string_lossy().into_owned();
    let cwd = rig.root.join("w1/repo").to_string_lossy().into_owned();

    then(&RunCtx {
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        root: &root,
        meta: &rig.meta,
        home: "/home/me",
        env: &lookup,
        real: &real,
        pass_env: &[],
        output_bytes: 40,
        grant_ms: 1000,
        cwd: &cwd,
        limits: Limits {
            max_pending: 3,
            expiry_ms: 600_000,
            max_per_hour: 20,
        },
        timeout_seconds: 120,
        allow,
        new_id: &|| ID.to_owned(),
        exec: &spawn,
        config_keys: &no_keys,
    })
}

pub(crate) fn strings(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

/// For workspace w1, with the matching digest.
pub(crate) fn store(rig: &Rig, edit: impl FnOnce(&mut Record)) -> Record {
    let mut record = Record {
        id: ID.to_owned(),
        argv: strings(&["tool", "go"]),
        cwd: rig.root.join("w1/repo").to_string_lossy().into_owned(),
        ws: "w1".to_owned(),
        why: "because".to_owned(),
        tainted: false,
        taint: Vec::new(),
        created_at: NOW,
        expires_at: NOW + 600_000,
        timeout_ms: 120_000,
        status: Status::Pending,
        digest: String::new(),
        permission: false,
        started_at: None,
        decided_at: None,
        refusal: None,
        note: None,
        result: None,
        why_you: None,
        stop: false,
    };

    edit(&mut record);
    record.digest = digest_of(&record).expect("a positive timeout");
    let mut file = json!({
        "v": 1, "id": record.id, "argv": record.argv, "tainted": record.tainted, "taint": record.taint,
        "status": "pending", "cwd": record.cwd, "ws": record.ws, "why": record.why,
        "argvKey": argv_key(&record.argv), "digest": record.digest, "createdAt": record.created_at,
        "expiresAt": record.expires_at, "timeoutMs": record.timeout_ms,
    });

    if let Some(why_you) = &record.why_you {
        file["whyYou"] = json!(why_you);
    }

    if record.permission {
        file["kind"] = json!("permission");
    }
    let dir = rig.meta.join("requests");

    fs::create_dir_all(&dir).expect("requests dir");
    fs::write(dir.join(format!("{ID}.json")), file.to_string()).expect("request file");

    record
}

pub(crate) fn lines(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).expect("json line"))
        .collect()
}

pub(crate) fn clock() -> i64 {
    NOW + 1
}
