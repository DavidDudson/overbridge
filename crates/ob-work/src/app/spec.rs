//! The apps a repo declares, their records and the words of their status.

use std::path::PathBuf;

use ob_cli::Env;
use ob_config::Json;
use serde_json::{Map, Value, json};

use super::host::Host;

/// How an app is asked whether it is up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Ready {
    /// Any answer to a GET on `url` (its `{port}` filled in).
    Http(String),
    /// A connection to `port`, else the app's own port.
    Tcp(Option<u16>),
}

/// One app of a repo's config.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Spec {
    pub(crate) id: String,
    pub(crate) dir: String,
    pub(crate) start: String,
    pub(crate) prepare: Option<String>,
    pub(crate) stop: Option<String>,
    pub(crate) ports: Vec<u16>,
    pub(crate) open: bool,
    pub(crate) ready: Option<Ready>,
}

/// What an app's record file holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Record {
    pub(crate) pid: u32,
    pub(crate) port: Option<u16>,
    pub(crate) started_at_ms: u64,
}

/// An app's state, as the command prints it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    Stopped,
    Starting,
    Running,
    Exited,
}

impl Status {
    const fn word(self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Exited => "exited",
        }
    }
}

/// The apps of a resolved repo config, or None when one is of a kind this port leaves to TypeScript.
pub(crate) fn specs_of(config: &Json) -> Option<Vec<Spec>> {
    let apps = config.get("apps")?.as_array()?;

    apps.iter().map(spec_of).collect()
}

/// A readiness probe, or None for a kind this port leaves to TypeScript.
fn ready_of(rec: &Value) -> Option<Ready> {
    Some(match rec.get("kind")?.as_str()? {
        "http" => {
            let url = rec.get("url")?.as_str()?;

            if !url.starts_with("http://") {
                return None;
            }
            Ready::Http(url.to_owned())
        }
        "tcp" => Ready::Tcp(match rec.get("port") {
            None | Some(Value::Null) => None,
            Some(part) => Some(u16::try_from(part.as_u64()?).ok()?),
        }),
        _ => return None,
    })
}

pub(crate) fn spec_of(app: &Value) -> Option<Spec> {
    if app.get("when")?.as_str()? != "always" {
        return None;
    }
    let text = |key: &str| app.get(key).and_then(Value::as_str).map(str::to_owned);
    let ports = app
        .get("ports")?
        .as_array()?
        .iter()
        .map(|part| part.as_u64().and_then(|part| u16::try_from(part).ok()))
        .collect::<Option<Vec<_>>>()?;
    let ready = match app.get("ready") {
        None | Some(Value::Null) => None,
        Some(rec) => Some(ready_of(rec)?),
    };

    Some(Spec {
        id: text("id")?,
        dir: text("dir")?,
        start: text("start")?,
        prepare: text("prepare"),
        stop: text("stop"),
        ports,
        open: app.get("open")?.as_bool()?,
        ready,
    })
}

/// A repo's apps in a workspace.
#[derive(Debug, Clone)]
pub(crate) struct Found {
    pub(crate) repo: String,
    pub(crate) dir: PathBuf,
    pub(crate) spec: Spec,
}

pub(crate) fn apps_dir(env: &Env, ws: &str, repo: &str) -> PathBuf {
    env.root
        .join(ws)
        .join(".overbridge")
        .join("apps")
        .join(repo)
}

pub(crate) fn record_path(env: &Env, ws: &str, repo: &str, id: &str) -> PathBuf {
    apps_dir(env, ws, repo).join(format!("{id}.json"))
}

pub(crate) fn log_path(env: &Env, ws: &str, repo: &str, id: &str) -> PathBuf {
    apps_dir(env, ws, repo).join(format!("{id}.log"))
}

/// The record of an app, none when it is missing or names a pid a group signal must not reach (0 and 1).
pub(crate) fn read_record(env: &Env, ws: &str, repo: &str, id: &str) -> Option<Record> {
    let raw: Value =
        serde_json::from_str(&std::fs::read_to_string(record_path(env, ws, repo, id)).ok()?)
            .ok()?;
    let pid = u32::try_from(raw.get("pid").and_then(Value::as_u64).unwrap_or(0)).ok()?;

    if pid <= 1 {
        return None;
    }
    let port = raw
        .get("port")
        .and_then(Value::as_u64)
        .and_then(|part| u16::try_from(part).ok());
    let started_at_ms = raw.get("startedAtMs").and_then(Value::as_u64).unwrap_or(0);

    Some(Record {
        pid,
        port,
        started_at_ms,
    })
}

pub(crate) fn write_record(env: &Env, ws: &str, repo: &str, id: &str, rec: &Record) -> bool {
    let mut map = Map::new();

    map.insert("pid".into(), json!(rec.pid));
    map.insert("startedAtMs".into(), json!(rec.started_at_ms));

    if let Some(part) = rec.port {
        map.insert("port".into(), json!(part));
    }

    std::fs::write(
        record_path(env, ws, repo, id),
        format!("{}\n", Value::Object(map)),
    )
    .is_ok()
}

pub(crate) fn status_of(env: &Env, host: &dyn Host, ws: &str, func: &Found) -> Status {
    let Some(record) = read_record(env, ws, &func.repo, &func.spec.id) else {
        return Status::Stopped;
    };

    if !host.alive(record.pid) {
        return Status::Exited;
    }

    match &func.spec.ready {
        Some(rec) if !host.ready(rec, record.port) => Status::Starting,
        _ => Status::Running,
    }
}

pub(crate) fn describe(env: &Env, host: &dyn Host, ws: &str, func: &Found) -> String {
    let status = status_of(env, host, ws, func);
    let port = read_record(env, ws, &func.repo, &func.spec.id)
        .and_then(|rec| rec.port)
        .map_or_default(|part| format!(" :{part}"));
    let port = if status == Status::Stopped {
        String::new()
    } else {
        port
    };

    format!("{}/{}: {}{port}", func.repo, func.spec.id, status.word())
}
