//! The apps a repo declares, their records and the words of their status.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::host::{Host, Ready, with_port};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    pub id: String,
    pub dir: String,
    pub start: String,
    pub prepare: Option<String>,
    pub stop: Option<String>,
    pub ports: Vec<u16>,
    pub open: bool,
    pub ready: Option<Ready>,
    /// `when: feature-branch`: offered only off the repo's default branch.
    pub feature_branch: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Starter {
    User,
    Agent,
}

impl Starter {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Agent => "agent",
        }
    }

    fn of(word: &str) -> Option<Self> {
        match word {
            "user" => Some(Self::User),
            "agent" => Some(Self::Agent),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Record {
    pub pid: u32,
    pub port: Option<u16>,
    pub started_at_ms: u64,
    pub by: Option<Starter>,
    pub preferred: Option<u16>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Stopped,
    Starting,
    Running,
    Exited,
}

impl Status {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Exited => "exited",
        }
    }
}

impl Spec {
    /// The `ready: http:` url, with its `{port}`.
    #[must_use]
    pub fn ready_url(&self) -> Option<&str> {
        match &self.ready {
            Some(Ready::Http(url)) => Some(url),
            Some(Ready::Tcp(_)) | None => None,
        }
    }
}

/// The config's `label`, else the id.
#[must_use]
pub fn label_of(app: &Value, id: &str) -> String {
    app.get("label")
        .and_then(Value::as_str)
        .unwrap_or(id)
        .to_owned()
}

/// The ready url with the recorded port, else `localhost` on that port.
#[must_use]
pub fn url_of(ready_url: Option<&str>, port: Option<u16>) -> Option<String> {
    ready_url.map_or_else(
        || port.map(|part| format!("http://localhost:{part}")),
        |url| Some(with_port(url, port)),
    )
}

/// None when one is not in the shape the schema allows.
#[must_use]
pub fn specs_of(config: &Value) -> Option<Vec<Spec>> {
    let apps = config.get("apps")?.as_array()?;

    apps.iter().map(spec_of).collect()
}

/// Every app counts, whatever its `when` and readiness probe: neither changes whether a recorded process is alive.
/// An entry with no id or no `dir` is not an app and is left out.
#[must_use]
pub fn stoppable_of(config: &Value) -> Vec<Spec> {
    config
        .get("apps")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|app| {
            let text = |key: &str| app.get(key).and_then(Value::as_str).map(str::to_owned);

            Some(Spec {
                id: text("id")?,
                dir: text("dir")?,
                start: text("start").unwrap_or_default(),
                prepare: text("prepare"),
                stop: text("stop"),
                ports: Vec::new(),
                open: false,
                ready: None,
                feature_branch: false,
            })
        })
        .collect()
}

/// None for a probe not in the shape the schema allows.
fn ready_of(rec: &Value) -> Option<Ready> {
    Some(match rec.get("kind")?.as_str()? {
        "http" => {
            let url = rec.get("url")?.as_str()?;

            if !url.starts_with("http://") && !url.starts_with("https://") {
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

#[must_use]
pub fn spec_of(app: &Value) -> Option<Spec> {
    let feature_branch = match app.get("when")?.as_str()? {
        "always" => false,
        "feature-branch" => true,
        _ => return None,
    };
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
        feature_branch,
    })
}

#[derive(Debug, Clone)]
pub struct Found {
    pub repo: String,
    pub dir: PathBuf,
    pub spec: Spec,
}

#[must_use]
pub fn apps_dir(root: &Path, ws: &str, repo: &str) -> PathBuf {
    root.join(ws).join(".overbridge").join("apps").join(repo)
}

#[must_use]
pub fn record_path(root: &Path, ws: &str, repo: &str, id: &str) -> PathBuf {
    apps_dir(root, ws, repo).join(format!("{id}.json"))
}

#[must_use]
pub fn log_path(root: &Path, ws: &str, repo: &str, id: &str) -> PathBuf {
    apps_dir(root, ws, repo).join(format!("{id}.log"))
}

/// None when missing, or when it names a pid a group signal must not reach (0 and 1).
#[must_use]
pub fn read_record(root: &Path, ws: &str, repo: &str, id: &str) -> Option<Record> {
    let raw: Value =
        serde_json::from_str(&std::fs::read_to_string(record_path(root, ws, repo, id)).ok()?)
            .ok()?;
    let pid = u32::try_from(raw.get("pid").and_then(Value::as_u64).unwrap_or(0)).ok()?;

    if pid <= 1 {
        return None;
    }
    let port_of = |key: &str| {
        raw.get(key)
            .and_then(Value::as_u64)
            .and_then(|part| u16::try_from(part).ok())
    };
    let port = port_of("port");
    let preferred = port_of("preferred");
    let by = raw.get("by").and_then(Value::as_str).and_then(Starter::of);
    let started_at_ms = raw.get("startedAtMs").and_then(Value::as_u64).unwrap_or(0);

    Some(Record {
        pid,
        port,
        started_at_ms,
        by,
        preferred,
    })
}

#[must_use]
pub fn write_record(root: &Path, ws: &str, repo: &str, id: &str, rec: &Record) -> bool {
    let mut map = Map::new();

    map.insert("pid".into(), json!(rec.pid));
    map.insert("startedAtMs".into(), json!(rec.started_at_ms));

    if let Some(part) = rec.port {
        map.insert("port".into(), json!(part));
    }

    if let Some(by) = rec.by {
        map.insert("by".into(), json!(by.word()));
    }

    if let Some(part) = rec.preferred {
        map.insert("preferred".into(), json!(part));
    }

    std::fs::write(
        record_path(root, ws, repo, id),
        format!("{}\n", Value::Object(map)),
    )
    .is_ok()
}

#[must_use]
pub fn status_of(root: &Path, host: &dyn Host, ws: &str, func: &Found) -> Status {
    let Some(record) = read_record(root, ws, &func.repo, &func.spec.id) else {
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

#[must_use]
pub fn describe(root: &Path, host: &dyn Host, ws: &str, func: &Found) -> String {
    let status = status_of(root, host, ws, func);
    let port = read_record(root, ws, &func.repo, &func.spec.id)
        .and_then(|rec| rec.port)
        .map_or_default(|part| format!(" :{part}"));
    let port = if status == Status::Stopped {
        String::new()
    } else {
        port
    };

    format!("{}/{}: {}{port}", func.repo, func.spec.id, status.word())
}
