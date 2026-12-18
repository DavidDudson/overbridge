//! The language server host inside obd: the I/O half of `lsp_route`.
//!
//! `LspHandle` owns the pool ([`ob_lsp::host::Host`]) behind one lock and the real [`Spawner`]: servers are started niced,
//! refused while the machine is under pressure, and measured through `ob-proc`. Queries block while a server starts (at most
//! `lsp.start-wait`), so the daemon calls [`answer`] on a blocking thread.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ob_lsp::host::{Doc, Event, Host, Request, Server, Spawner};
use ob_lsp::policy::Key;
use ob_lsp::{Client, ClientError, file_uri};
use ob_proc::{ProcFs, ProcInfo};
use serde_json::{Value, json};

use crate::handler::Reply;
use crate::lsp_route::{Call, QueryBody, init_options, reply_of};
use crate::pressure_state::read_pressure;

/// How long the `initialize` exchange may take. Indexing happens after it, so a server that cannot answer is stuck.
const INITIALIZE_DEADLINE: Duration = Duration::from_secs(30);

/// The niceness servers index at, so a build or an agent keeps the CPU.
const INDEX_NICE: &str = "10";

/// How often the pool is swept for idle, oversized and dead servers.
pub const SWEEP_EVERY: Duration = Duration::from_secs(30);

/// The real process port.
#[derive(Debug)]
struct NativeSpawner {
    meta: PathBuf,
    procs: Option<ProcFs>,
}

impl NativeSpawner {
    fn new(meta: PathBuf) -> Self {
        Self {
            meta,
            procs: ProcFs::system(),
        }
    }
}

/// The folder a server of `key` builds into, apart from every other build.
fn target_dir(meta: &Path, key: &Key) -> PathBuf {
    let name: String = key
        .root
        .display()
        .to_string()
        .chars()
        .map(|item| {
            if item.is_ascii_alphanumeric() {
                item
            } else {
                '_'
            }
        })
        .collect();

    meta.join("lsp")
        .join("target")
        .join(format!("{}{name}", key.lang))
}

impl Spawner for NativeSpawner {
    fn may_start(&self) -> bool {
        let state = read_pressure(&self.meta);

        state.level == 0 && state.hot == 0
    }

    fn spawn(
        &self,
        key: &Key,
        section: &ob_lsp::config::LspSection,
    ) -> Result<Box<dyn Server>, ClientError> {
        let entry = section
            .server(&key.lang)
            .ok_or_else(|| ClientError::Spawn {
                program: key.lang.clone(),
                source: std::io::Error::new(std::io::ErrorKind::NotFound, "no server configured"),
            })?;
        let mut argv: Vec<&str> = Vec::new();
        let program = if section.polite {
            argv.extend(["-n", INDEX_NICE, entry.command.as_str()]);
            "nice"
        } else {
            entry.command.as_str()
        };
        argv.extend(entry.args.iter().map(String::as_str));

        let mut client = Client::spawn(program, &argv, &key.root)?;
        let options = init_options(&key.lang, &target_dir(&self.meta, key));
        client.initialize(&key.root, &options, INITIALIZE_DEADLINE)?;

        Ok(Box::new(client))
    }

    fn rss(&self, pid: u32) -> Option<u64> {
        let all = self.procs.as_ref()?.list_proc_info(&[], false)?;

        Some(subtree_rss_bytes(&all, pid))
    }
}

/// Resident bytes of `root` and every process below it.
fn subtree_rss_bytes(all: &[ProcInfo], root: u32) -> u64 {
    let mut total_kib = 0_u64;
    let mut queue = vec![root];

    while let Some(next) = queue.pop() {
        for item in all {
            if item.pid == next {
                total_kib = total_kib.saturating_add(item.rss_kb);
            } else if item.ppid == next {
                queue.push(item.pid);
            }
        }
    }

    total_kib.saturating_mul(1024)
}

/// What `Core` holds once obd hosts language servers.
#[derive(Clone)]
pub struct LspHandle {
    host: Arc<Mutex<Host<NativeSpawner>>>,
    epoch: Instant,
}

impl std::fmt::Debug for LspHandle {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("LspHandle").finish_non_exhaustive()
    }
}

impl LspHandle {
    /// A pool under `section`'s bounds, with state files under `meta`.
    #[must_use]
    pub fn new(section: ob_lsp::config::LspSection, meta: PathBuf) -> Self {
        Self {
            host: Arc::new(Mutex::new(Host::new(NativeSpawner::new(meta), section))),
            epoch: Instant::now(),
        }
    }

    /// Whether a server runs, which keeps the daemon from exiting for being idle.
    #[must_use]
    pub fn busy(&self) -> bool {
        self.lock().busy()
    }

    /// Stop the idle, oversized and dead servers; what was stopped is returned for the log.
    #[must_use]
    pub fn sweep(&self) -> Vec<Event> {
        let now = self.epoch.elapsed();

        self.lock().sweep(now)
    }

    /// Stop every server, because the daemon is going away.
    pub fn stop_all(&self) {
        self.lock().stop_where(|_key| true);
    }

    fn lock(&self) -> MutexGuard<'_, Host<NativeSpawner>> {
        self.host.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Answer one call. Blocks while a server starts, so run it on a blocking thread.
#[must_use]
pub fn answer(handle: &LspHandle, call: Call, bytes: &[u8]) -> Reply {
    match call {
        Call::Status => status(handle),
        Call::Query => query(handle, bytes),
    }
}

fn status(handle: &LspHandle) -> Reply {
    let now = handle.epoch.elapsed();
    let rows: Vec<Value> = handle
        .lock()
        .status(now)
        .into_iter()
        .map(|row| {
            json!({
                "lang": row.key.lang,
                "root": row.key.root.display().to_string(),
                "state": row.state,
                "rssBytes": row.rss,
                "idleSeconds": row.idle_for.as_secs(),
            })
        })
        .collect();

    Reply::json(200, &json!({"servers": rows}))
}

fn query(handle: &LspHandle, bytes: &[u8]) -> Reply {
    let body = match serde_json::from_slice::<QueryBody>(bytes) {
        Ok(body) => body,
        Err(error) => return Reply::json(400, &json!({"error": error.to_string()})),
    };
    if let Some(problem) = body.problem() {
        return Reply::json(400, &json!({"error": problem}));
    }
    let doc = match body.file.as_deref().map(|file| read_doc(file, &body.lang)) {
        Some(Ok(doc)) => Some(doc),
        Some(Err(error)) => return Reply::json(404, &json!({"error": error.to_string()})),
        None => None,
    };
    let key = body.key();
    let request = Request {
        key: &key,
        doc: doc.as_ref(),
        method: &body.method,
        params: &body.params,
    };
    let now = handle.epoch.elapsed();
    let (status_code, reply) = reply_of(&handle.lock().query(&request, now));

    Reply::json(status_code, &reply)
}

fn read_doc(file: &Path, lang: &str) -> std::io::Result<Doc> {
    Ok(Doc {
        uri: file_uri(file),
        language_id: lang.to_owned(),
        text: std::fs::read_to_string(file)?,
    })
}

#[cfg(test)]
mod tests {
    use ob_lsp::config::LspSection;
    use pretty_assertions::assert_eq;

    use super::*;

    fn info(pid: u32, parent: u32, rss_kb: u64) -> ProcInfo {
        ProcInfo {
            pid,
            ppid: parent,
            comm: String::new(),
            command: String::new(),
            cpu_percent: 0.0,
            cpu_seconds: 0.0,
            rss_kb,
            elapsed_seconds: 0.0,
            env: std::collections::BTreeMap::new(),
            cwd: None,
            proc_state: None,
        }
    }

    #[test]
    fn the_resident_size_counts_the_whole_subtree_only() {
        let all = [
            info(10, 1, 100),
            info(11, 10, 20),
            info(12, 11, 3),
            info(20, 1, 999),
        ];

        assert_eq!(subtree_rss_bytes(&all, 10), 123 * 1024);
    }

    #[test]
    fn target_folders_differ_by_root_and_stay_under_the_meta_dir() {
        let key = |root: &str| Key {
            root: PathBuf::from(root),
            lang: "rust".into(),
        };
        let first = target_dir(Path::new("/m"), &key("/w/a/repo"));
        let second = target_dir(Path::new("/m"), &key("/w/b/repo"));

        assert_eq!(first, PathBuf::from("/m/lsp/target/rust_w_a_repo"));
        assert_ne!(first, second);
    }

    fn handle(section: LspSection) -> LspHandle {
        LspHandle::new(section, std::env::temp_dir().join("obd-lsp-test-none"))
    }

    #[test]
    fn a_query_that_is_not_json_is_a_400_and_names_nothing_started() {
        let pool = handle(LspSection::default());

        assert_eq!(answer(&pool, Call::Query, b"nope").status, 400);
        assert_eq!(
            answer(
                &pool,
                Call::Query,
                br#"{"lang":"rust","root":"x","method":"m"}"#
            )
            .status,
            400
        );
        assert!(!pool.busy());
    }

    #[test]
    fn a_server_that_cannot_start_is_unavailable_not_a_hang() {
        let mut section = LspSection {
            polite: false,
            ..LspSection::default()
        };
        section.servers[0].command = "obd-lsp-test-no-such-program".into();
        let pool = handle(section);
        let reply = answer(
            &pool,
            Call::Query,
            br#"{"lang":"rust","root":"/","method":"workspace/symbol","params":{"query":"x"}}"#,
        );

        assert_eq!(reply.status, 503);
        assert!(reply.body.contains("unavailable"));
        assert_eq!(answer(&pool, Call::Status, b"").status, 200);
    }
}
