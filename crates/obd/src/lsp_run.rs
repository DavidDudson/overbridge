//! The language server host inside obd: the I/O half of `lsp_route`.
//!
//! `LspHandle` owns the pool ([`ob_lsp::host::Host`]) behind one lock and the real [`Spawner`]: servers are started niced,
//! refused while the machine is under pressure, and measured through `ob-proc`. Queries block while a server starts (at most
//! `lsp.start-wait`), so the daemon calls [`answer`] on a blocking thread.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use ob_automation::Note;
use ob_lsp::config::{LspSection, ServerEntry};
use ob_lsp::host::{Doc, Event, EventKind, Host, Request, Server, Spawner};
use ob_lsp::policy::{Folder, Key, over_budget};
use ob_lsp::watch::{Scan, Stamp, Watch};
use ob_lsp::{Client, ClientError, file_uri};
use ob_proc::{ProcFs, ProcInfo};
use ob_proto::state::State;
use serde_json::{Value, json};

use crate::handler::Reply;
use crate::lsp_life::{
    is_gone, is_unserved, locate, marker_plan, plain_segment, project_root, refusal, target_dir,
};
use crate::lsp_route::{
    Call, DiagnosticsBody, QueryBody, diagnostics_reply, init_options, reply_of,
};
use ob_machine::pressure_state::read_pressure;

/// How long the `initialize` exchange may take. Indexing happens after it, so a server that cannot answer is stuck.
const INITIALIZE_DEADLINE: Duration = Duration::from_secs(30);

/// The niceness servers index at, so a build or an agent keeps the CPU.
const INDEX_NICE: &str = "10";

/// How often the pool is swept for idle, oversized and dead servers.
pub const SWEEP_EVERY: Duration = Duration::from_secs(30);

/// The disk budget is checked once per this many sweeps: walking build folders is the dearest thing a sweep does.
const DISK_EVERY: u32 = 20;

/// A branch change touching more files than this restarts the server instead of listing them.
const CHANGED_MAX: usize = 2000;

/// How long `git diff` may take to list what a branch change touched.
const DIFF_LIMIT: Duration = Duration::from_secs(20);

/// The real process port.
#[derive(Debug)]
struct NativeSpawner {
    root: PathBuf,
    meta: PathBuf,
    procs: Option<ProcFs>,
}

impl NativeSpawner {
    fn new(root: PathBuf, meta: PathBuf) -> Self {
        Self {
            root,
            meta,
            procs: ProcFs::system(),
        }
    }
}

impl Spawner for NativeSpawner {
    fn may_start(&self) -> bool {
        let state = read_pressure(&self.meta);

        state.level == 0 && state.hot == 0
    }

    fn spawn(&self, key: &Key, section: &LspSection) -> Result<Box<dyn Server>, ClientError> {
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

        let Some(workspace) = locate(&self.root, &key.root) else {
            return Err(ClientError::Spawn {
                program: key.lang.clone(),
                source: std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "root is not inside a workspace",
                ),
            });
        };
        let mut client = Client::spawn(program, &argv, &key.root)?;
        let options = init_options(entry, &target_dir(&self.meta, &workspace.ws));
        if let Err(error) = client.initialize(&key.root, &options, INITIALIZE_DEADLINE) {
            client.kill();
            return Err(error);
        }
        if entry.ready_after_handshake {
            client.assume_ready();
        }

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
    root: PathBuf,
    meta: PathBuf,
    section: LspSection,
    heads: Arc<Mutex<HashMap<Key, String>>>,
    watches: Arc<Mutex<HashMap<Key, Watch>>>,
    sweeps: Arc<AtomicU32>,
}

impl std::fmt::Debug for LspHandle {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("LspHandle").finish_non_exhaustive()
    }
}

impl LspHandle {
    /// A pool under `section`'s bounds for the workspaces of `root`, with state files under `meta`.
    #[must_use]
    pub fn new(section: LspSection, root: PathBuf, meta: PathBuf) -> Self {
        Self {
            host: Arc::new(Mutex::new(Host::new(
                NativeSpawner::new(root.clone(), meta.clone()),
                section.clone(),
            ))),
            epoch: Instant::now(),
            root,
            meta,
            section,
            heads: Arc::default(),
            watches: Arc::default(),
            sweeps: Arc::default(),
        }
    }

    /// Whether a server runs, which keeps the daemon from exiting for being idle.
    #[must_use]
    pub fn busy(&self) -> bool {
        self.lock().busy()
    }

    /// One pass of upkeep: stop the idle, oversized and dead servers, the servers of workspaces that are no longer served,
    /// delete the build folders of workspaces that are gone, and now and then hold the build folders to their budget. What
    /// the pool stopped is returned for the log.
    #[must_use]
    pub fn sweep(&self) -> Vec<Event> {
        let now = self.epoch.elapsed();
        let state = read_state(&self.meta);
        let events = self.lock().sweep(now);
        let stopped = self.record_stops(&events);
        let unserved = self.stop_unserved(state.as_ref());
        if stopped == 0 && unserved == 0 {
            let note = Note::idle(("lsp", "scan"), "no server to stop");
            self.journal().note(&note);
        }
        self.delete_gone_folders(state.as_ref());
        self.reconcile_markers(state.as_ref());
        self.sync_heads();
        self.sync_files();
        if self
            .sweeps
            .fetch_add(1, Ordering::Relaxed)
            .is_multiple_of(DISK_EVERY)
        {
            self.hold_disk_budget();
        }

        events
    }

    /// Stop every server, because the daemon is going away.
    pub fn stop_all(&self) {
        self.lock().stop_where(|_key| true);
    }

    fn lock(&self) -> MutexGuard<'_, Host<NativeSpawner>> {
        self.host.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Stop the servers whose workspace is removed, iceboxed, admin, review or unknown. A state that cannot be read stops
    /// nothing here (queries are refused meanwhile).
    fn stop_unserved(&self, state: Option<&State>) -> usize {
        if state.is_none() {
            return 0;
        }
        let stopped = self
            .lock()
            .stop_where(|key| is_unserved(&self.root, key, state));
        for key in &stopped {
            self.record_stop("stop-unserved", key, "its workspace is no longer served");
            tracing::info!(lang = %key.lang, root = %key.root.display(), "lsp server stopped with its workspace");
        }

        stopped.len()
    }

    fn journal(&self) -> ob_automation::Log {
        ob_automation::root_log(&self.root, &self.meta)
    }

    fn record_stop(&self, action: &'static str, key: &Key, why: &str) {
        let found = locate(&self.root, &key.root);
        let note = Note::done(("lsp", action), why).target(&key.lang);
        let note = found.as_ref().map_or(note, |found| note.ws(&found.ws));

        self.journal().note(&note);
    }

    /// Logs the idle and oversize stops among `events`; returns how many.
    fn record_stops(&self, events: &[Event]) -> usize {
        events
            .iter()
            .filter_map(|event| {
                let (action, why) = match event.kind {
                    EventKind::Idle => ("stop-idle", "no query within the idle timeout"),
                    EventKind::OverMemory => ("stop-oversize", "it grew past lsp.max-rss"),
                    EventKind::Crashed | EventKind::Evicted => return None,
                };

                self.record_stop(action, &event.key, why);
                Some(())
            })
            .count()
    }

    /// Make `<meta>/lsp-optin` list exactly the workspaces that may be served, so the hook's stat agrees with the state. An
    /// unreadable state changes nothing.
    fn reconcile_markers(&self, state: Option<&State>) {
        let Some(state) = state else {
            return;
        };
        let folder = self.meta.join("lsp-optin");
        let existing: Vec<String> = std::fs::read_dir(&folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.file_name().to_str().map(str::to_owned))
            .collect();
        let (add, remove) = marker_plan(state, &existing);

        if !add.is_empty() {
            drop(std::fs::create_dir_all(&folder));
        }
        for ws in add {
            drop(std::fs::write(folder.join(ws), b""));
        }
        for ws in remove.into_iter().filter(|ws| plain_segment(ws)) {
            drop(std::fs::remove_file(folder.join(ws)));
        }
    }

    /// Delete the build folder of every workspace the state proves is gone.
    fn delete_gone_folders(&self, state: Option<&State>) {
        let Ok(entries) = std::fs::read_dir(self.meta.join("lsp")) else {
            return;
        };
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if plain_segment(&name) && is_gone(&name, state) && !self.serves_workspace(&name) {
                self.delete_build(&name, "its workspace is gone");
            }
        }
    }

    fn serves_workspace(&self, ws: &str) -> bool {
        self.lock()
            .keys()
            .iter()
            .any(|key| locate(&self.root, &key.root).is_some_and(|found| found.ws == ws))
    }

    /// Delete the quietest workspaces' build folders until all fit `max-target-size`.
    fn hold_disk_budget(&self) {
        let Ok(entries) = std::fs::read_dir(self.meta.join("lsp")) else {
            return;
        };
        let folders: Vec<Folder> = entries
            .flatten()
            .filter_map(|entry| {
                let ws = entry
                    .file_name()
                    .to_str()
                    .filter(|name| plain_segment(name))?
                    .to_owned();
                let age = entry
                    .metadata()
                    .and_then(|meta| meta.modified())
                    .ok()
                    .and_then(|time| SystemTime::now().duration_since(time).ok())
                    .unwrap_or_default();

                Some(Folder {
                    bytes: dir_bytes(&entry.path()),
                    in_use: self.serves_workspace(&ws),
                    ws,
                    age,
                })
            })
            .collect();
        let budget = u64::from(self.section.max_target_size.bytes());

        for ws in over_budget(&folders, budget) {
            self.delete_build(&ws, "build folders grew past lsp.max-target-size");
        }
    }

    fn delete_build(&self, ws: &str, why: &str) {
        if std::fs::remove_dir_all(self.meta.join("lsp").join(ws)).is_ok() {
            let note = Note::done(("lsp", "delete-build"), why).ws(ws);
            self.journal().note(&note);
        }
    }

    /// A branch switch rewrites files behind the server's back. For each running server's worktree, when HEAD moved, tell it
    /// which files changed, or stop it (the next call starts it again) when that cannot be listed.
    fn sync_heads(&self) {
        let keys = self.lock().keys();
        for key in keys {
            let Some(found) = locate(&self.root, &key.root) else {
                continue;
            };
            let Some(now) = read_head(&found.worktree) else {
                continue;
            };
            let before = self
                .heads
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(key.clone(), now.clone());
            let Some(before) = before.filter(|old| *old != now) else {
                continue;
            };
            match changed_files(&found.worktree, &before, &now) {
                Some(files) if files.len() <= CHANGED_MAX => {
                    let uris: Vec<String> = files.iter().map(|file| file_uri(file)).collect();
                    self.lock().changed(&key, &uris);
                }
                _ => {
                    self.lock().stop_where(|other| *other == key);
                }
            }
        }
    }

    /// A formatter, a generator or a shell edit rewrites files behind a server's back. For each running server whose look is due
    /// (`lsp.watch-interval`), scan its project's source files and tell the server which ones differ from the last scan. A
    /// project with more files than `lsp.watch-max-files` is not watched.
    fn sync_files(&self) {
        let interval = Duration::from_millis(u64::from(self.section.watch_interval.millis()));
        let now = self.epoch.elapsed();
        let keys = self.lock().keys();

        self.watches
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|key, _| keys.contains(key));
        for key in keys {
            let due = self
                .watches
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(key.clone())
                .or_default()
                .due(now, interval);
            let Some(entry) = self.section.server(&key.lang).filter(|_| due) else {
                continue;
            };
            let scan = scan_tree(&key.root, entry, &self.section).unwrap_or_default();
            let changed = self
                .watches
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(key.clone())
                .or_default()
                .fold(now, scan);

            if !changed.is_empty() {
                let uris: Vec<String> = changed.iter().map(|file| file_uri(file)).collect();
                self.lock().changed(&key, &uris);
            }
        }
    }

    /// The server a query goes to, or the HTTP status and words of why it cannot be served.
    fn resolve(&self, body: &QueryBody, state: Option<&State>) -> Result<Key, (u16, String)> {
        let refuse = |status: u16, words: &str| Err((status, words.to_owned()));
        let Some(probe) = body.file.as_deref().or(body.root.as_deref()) else {
            return refuse(400, "name a root or a file");
        };
        let Some(found) = locate(&self.root, probe) else {
            return refuse(403, "the path is not inside a workspace worktree");
        };
        let items_of = |armada: &str| ob_fs::armada_items(&self.meta, armada);
        if let Some(reason) = refusal(&found.ws, state, &items_of) {
            return refuse(403, reason);
        }
        let entry = match (&body.lang, &body.file) {
            (Some(lang), _) => self.section.server(lang),
            (None, Some(file)) => self.section.server_for(file),
            (None, None) => None,
        };
        let Some(entry) = entry else {
            return refuse(404, "no server is configured for that language");
        };
        let root = match (&body.root, &body.file) {
            (Some(root), _) => root.clone(),
            (None, Some(file)) => {
                let Some(root) = project_root(
                    &found.worktree,
                    file,
                    &entry.root_markers,
                    entry.outermost_root,
                    Path::exists,
                ) else {
                    return refuse(404, "no project root marker above the file");
                };
                root
            }
            (None, None) => return refuse(400, "name a root or a file"),
        };
        if !root.starts_with(&found.worktree) {
            return refuse(403, "the root is outside the worktree of the file");
        }

        Ok(Key {
            root,
            lang: entry.lang.clone(),
        })
    }
}

/// `state.json` of the root, or none when it cannot be read.
fn read_state(meta: &Path) -> Option<State> {
    serde_json::from_str(&std::fs::read_to_string(meta.join("state.json")).ok()?).ok()
}

/// The commit a worktree's HEAD points at, read from its git files: a detached HEAD holds it, an attached one names a loose
/// ref. None when anything is unreadable or the ref is packed (the caller then sees no change).
fn read_head(worktree: &Path) -> Option<String> {
    let pointer = std::fs::read_to_string(worktree.join(".git")).ok()?;
    let gitdir = worktree.join(pointer.strip_prefix("gitdir:").unwrap_or(&pointer).trim());
    let head = std::fs::read_to_string(gitdir.join("HEAD")).ok()?;
    let head = head.trim();
    let Some(reference) = head.strip_prefix("ref: ") else {
        return Some(head.to_owned());
    };
    let common = std::fs::read_to_string(gitdir.join("commondir"))
        .map_or_else(|_| gitdir.clone(), |text| gitdir.join(text.trim()));

    std::fs::read_to_string(common.join(reference))
        .ok()
        .map(|sha| sha.trim().to_owned())
}

/// The files that differ between two commits, as absolute paths. None when git cannot say.
fn changed_files(worktree: &Path, before: &str, after: &str) -> Option<Vec<PathBuf>> {
    let out = ob_git::GitCall::new()
        .args(["diff", "--name-only", "--no-renames", before, after])
        .current_dir(worktree)
        .run(DIFF_LIMIT)
        .ok()?
        .trimmed();

    out.ok
        .then(|| out.stdout.lines().map(|line| worktree.join(line)).collect())
}

/// Whether a file is one the server cares about: a root marker by name, or one of its extensions.
fn is_project_file(entry: &ServerEntry, name: &str, path: &Path) -> bool {
    entry.root_markers.iter().any(|marker| *marker == *name)
        || path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| entry.extensions.iter().any(|known| known == extension))
}

/// The source files of a project (the server's extensions and root marker names) and how they look now, without entering the
/// folders `lsp.watch-skip` names or following links. None when there are more than `lsp.watch-max-files`.
fn scan_tree(root: &Path, entry: &ServerEntry, section: &LspSection) -> Option<Scan> {
    let max = usize::try_from(section.watch_max_files).unwrap_or(usize::MAX);
    let mut scan = Scan::new();
    let mut queue = vec![root.to_path_buf()];

    while let Some(folder) = queue.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for item in entries.flatten() {
            let Ok(kind) = item.file_type() else {
                continue;
            };
            let name = item.file_name();
            let name = name.to_string_lossy();

            let descend = kind.is_dir() && !section.watch_skip.iter().any(|skip| *skip == *name);

            if descend {
                queue.push(item.path());
            }

            if kind.is_dir() {
                continue;
            }

            let wanted = kind.is_file() && is_project_file(entry, &name, &item.path());
            let Some(meta) = item.metadata().ok().filter(|_| wanted) else {
                continue;
            };
            let modified_nanos = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
                .and_then(|span| u64::try_from(span.as_nanos()).ok())
                .unwrap_or_default();

            scan.insert(
                item.path(),
                Stamp {
                    modified_nanos,
                    bytes: meta.len(),
                },
            );
            if scan.len() > max {
                return None;
            }
        }
    }

    Some(scan)
}

/// Bytes of every file under `path`, links not followed.
fn dir_bytes(path: &Path) -> u64 {
    let mut total = 0_u64;
    let mut queue = vec![path.to_path_buf()];

    while let Some(next) = queue.pop() {
        let Ok(entries) = std::fs::read_dir(&next) else {
            continue;
        };
        for entry in entries.flatten() {
            match entry.metadata() {
                Ok(meta) if meta.is_dir() => queue.push(entry.path()),
                Ok(meta) => total = total.saturating_add(meta.len()),
                Err(_) => {}
            }
        }
    }

    total
}

/// Answer one call. Blocks while a server starts, so run it on a blocking thread.
#[must_use]
pub fn answer(handle: &LspHandle, call: Call, bytes: &[u8]) -> Reply {
    match call {
        Call::Status => status(handle),
        Call::Query => query(handle, bytes),
        Call::Diagnostics => diagnostics(handle, bytes),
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

    let opted_in: Vec<String> = read_state(&handle.meta).map_or_default(|state| {
        state
            .workspaces
            .keys()
            .filter(|ws| refusal(ws, Some(&state), &|_| None).is_none())
            .cloned()
            .collect()
    });

    Reply::json(
        200,
        &json!({"servers": rows, "optedIn": opted_in, "maxServers": handle.section.max_servers,
            "onFull": handle.section.on_full, "idleTimeoutSeconds": u64::from(handle.section.idle_timeout.millis()) / 1000}),
    )
}

/// What one call is about once its body is checked: the server's key and the file shown to it.
struct Prepared {
    key: Key,
    doc: Option<Doc>,
}

/// Check a body, find its server and read its file, or say why not as the reply.
fn prepare(handle: &LspHandle, body: &mut QueryBody) -> Result<Prepared, Reply> {
    if let Some(problem) = body.problem() {
        return Err(Reply::json(400, &json!({"error": problem})));
    }
    if let Some(file) = body.file.as_deref()
        && let Some(document) = body
            .params
            .get_mut("textDocument")
            .and_then(Value::as_object_mut)
    {
        document.insert("uri".into(), json!(file_uri(file)));
    }
    if let Some(file) = body.file.as_deref()
        && let Ok(real) = std::fs::canonicalize(file)
        && locate(&handle.root, &real).is_none()
    {
        let words = "the file resolves outside every workspace worktree";
        return Err(Reply::json(
            403,
            &json!({"state": "refused", "error": words}),
        ));
    }
    let state = read_state(&handle.meta);
    let key = match handle.resolve(body, state.as_ref()) {
        Ok(key) => key,
        Err((status_code, words)) => {
            return Err(Reply::json(
                status_code,
                &json!({"state": "refused", "error": words}),
            ));
        }
    };
    let language = |file: &Path| {
        handle
            .section
            .server(&key.lang)
            .map_or_else(|| key.lang.clone(), |entry| entry.language_id(file))
    };
    let doc = match body
        .file
        .as_deref()
        .map(|file| read_doc(file, &language(file)))
    {
        Some(Ok(doc)) => Some(doc),
        Some(Err(error)) => {
            return Err(Reply::json(404, &json!({"error": error.to_string()})));
        }
        None => None,
    };
    handle.sync_heads();
    handle.sync_files();

    Ok(Prepared { key, doc })
}

fn query(handle: &LspHandle, bytes: &[u8]) -> Reply {
    let mut body = match serde_json::from_slice::<QueryBody>(bytes) {
        Ok(body) => body,
        Err(error) => return Reply::json(400, &json!({"error": error.to_string()})),
    };
    let prepared = match prepare(handle, &mut body) {
        Ok(prepared) => prepared,
        Err(reply) => return reply,
    };
    let request = Request {
        key: &prepared.key,
        doc: prepared.doc.as_ref(),
        method: &body.method,
        params: &body.params,
    };
    let now = handle.epoch.elapsed();
    let (status_code, reply) = reply_of(&handle.lock().query(&request, now), &body.method);

    Reply::json(status_code, &reply)
}

fn diagnostics(handle: &LspHandle, bytes: &[u8]) -> Reply {
    let body = match serde_json::from_slice::<DiagnosticsBody>(bytes) {
        Ok(body) => body,
        Err(error) => return Reply::json(400, &json!({"error": error.to_string()})),
    };
    let prepared = match prepare(handle, &mut body.query()) {
        Ok(prepared) => prepared,
        Err(reply) => return reply,
    };
    let Some(doc) = prepared.doc else {
        return Reply::json(400, &json!({"error": "name a file"}));
    };
    let cap = Duration::from_millis(u64::from(handle.section.query_timeout.millis()));
    let wait = Duration::from_millis(u64::from(body.wait_ms)).min(cap);
    let now = handle.epoch.elapsed();
    let answer = handle.lock().diagnostics(&prepared.key, &doc, wait, now);
    let (status_code, reply) = diagnostics_reply(&answer);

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
    fn idle_and_oversize_stops_are_logged_and_a_crash_is_not() {
        let (dir, meta) = world();
        let handle = LspHandle::new(
            LspSection::default().with_provider_servers(crate::providers::PROVIDERS),
            dir.path().to_owned(),
            meta.clone(),
        );
        let event = |kind| Event {
            key: Key {
                root: dir.path().join("live").join("repo"),
                lang: "rust".to_owned(),
            },
            kind,
        };

        let stopped = handle.record_stops(&[
            event(EventKind::Idle),
            event(EventKind::Crashed),
            event(EventKind::OverMemory),
        ]);

        let mut found: Vec<_> = ob_automation::root_log(dir.path(), &meta)
            .page(&ob_automation::Query::default())
            .entries
            .into_iter()
            .map(|entry| (entry.action, entry.workspace))
            .collect();
        found.sort();
        let live = Some("live".to_owned());
        assert_eq!(stopped, 2);
        found.sort();
        assert_eq!(
            found,
            [
                ("stop-idle".to_owned(), live.clone()),
                ("stop-oversize".to_owned(), live),
            ]
        );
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

    /// A root with workspaces `live` and `ice` (each with a worktree `repo`) and a meta folder holding their state.
    fn world() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join(".overbridge");
        std::fs::create_dir_all(&meta).unwrap();
        for ws in ["live", "ice", "plain"] {
            let repo = dir.path().join(ws).join("repo");
            std::fs::create_dir_all(repo.join("src")).unwrap();
            std::fs::write(repo.join("Cargo.toml"), "").unwrap();
            std::fs::write(repo.join("src/lib.rs"), "fn main() {}").unwrap();
        }
        std::fs::write(
            meta.join("state.json"),
            r#"{"version":1,"workspaces":{"live":{"repos":{},"lsp":{"since":"x"}},"plain":{"repos":{}},"ice":{"repos":{},"lsp":{"since":"x"},"iceboxed":{"since":"x"}}}}"#,
        )
        .unwrap();

        (dir, meta)
    }

    fn handle(section: LspSection, root: &Path, meta: &Path) -> LspHandle {
        LspHandle::new(section, root.to_path_buf(), meta.to_path_buf())
    }

    fn ask(pool: &LspHandle, root: &Path, ws: &str) -> Reply {
        let file = root.join(ws).join("repo/src/lib.rs");
        let body = json!({"lang": "rust", "file": file, "method": "workspace/symbol", "params": {"query": "x"}});

        answer(pool, Call::Query, body.to_string().as_bytes())
    }

    #[test]
    fn a_bad_body_is_a_400_and_starts_nothing() {
        let (dir, meta) = world();
        let pool = handle(
            LspSection::default().with_provider_servers(crate::providers::PROVIDERS),
            dir.path(),
            &meta,
        );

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
    fn a_path_outside_every_worktree_or_in_an_iceboxed_workspace_is_refused() {
        let (dir, meta) = world();
        let pool = handle(
            LspSection::default().with_provider_servers(crate::providers::PROVIDERS),
            dir.path(),
            &meta,
        );
        let outside = br#"{"lang":"rust","file":"/etc/passwd","method":"m"}"#;

        assert_eq!(answer(&pool, Call::Query, outside).status, 403);
        assert_eq!(ask(&pool, dir.path(), "ice").status, 403);
        assert_eq!(ask(&pool, dir.path(), "plain").status, 403);
        assert_eq!(ask(&pool, dir.path(), "nobody").status, 403);
    }

    #[test]
    fn diagnostics_are_refused_without_the_opt_in_and_checked_like_a_query() {
        let (dir, meta) = world();
        let pool = handle(
            LspSection::default().with_provider_servers(crate::providers::PROVIDERS),
            dir.path(),
            &meta,
        );
        let ask = |ws: &str| {
            let file = dir.path().join(ws).join("repo/src/lib.rs");

            answer(
                &pool,
                Call::Diagnostics,
                json!({"file": file, "waitMs": 300}).to_string().as_bytes(),
            )
            .status
        };

        assert_eq!(ask("plain"), 403);
        assert_eq!(ask("ice"), 403);
        assert_eq!(
            answer(&pool, Call::Diagnostics, br#"{"file":"x.rs"}"#).status,
            400
        );
        assert_eq!(
            answer(&pool, Call::Diagnostics, br#"{"cmd":"x"}"#).status,
            400
        );
        assert!(!pool.busy());
    }

    #[test]
    fn an_unreadable_state_serves_nothing() {
        let (dir, meta) = world();
        std::fs::remove_file(meta.join("state.json")).unwrap();
        let pool = handle(
            LspSection::default().with_provider_servers(crate::providers::PROVIDERS),
            dir.path(),
            &meta,
        );

        assert_eq!(ask(&pool, dir.path(), "live").status, 403);
    }

    #[test]
    fn a_server_that_cannot_start_is_unavailable_not_a_hang() {
        let (dir, meta) = world();
        let mut section = LspSection {
            polite: false,
            ..LspSection::default().with_provider_servers(crate::providers::PROVIDERS)
        };
        section.servers[0].command = "obd-lsp-test-no-such-program".into();
        let pool = handle(section, dir.path(), &meta);
        let reply = ask(&pool, dir.path(), "live");

        assert_eq!(reply.status, 503);
        assert!(reply.body.contains("unavailable"));
        assert_eq!(answer(&pool, Call::Status, b"").status, 200);
    }

    #[test]
    fn a_gone_workspace_loses_its_build_folder_and_a_live_one_keeps_it() {
        let (dir, meta) = world();
        for ws in ["live", "ice", "gone"] {
            std::fs::create_dir_all(meta.join("lsp").join(ws).join("target")).unwrap();
        }
        let pool = handle(
            LspSection::default().with_provider_servers(crate::providers::PROVIDERS),
            dir.path(),
            &meta,
        );

        let stopped = pool.sweep();

        assert_eq!(stopped, []);
        assert!(meta.join("lsp/live/target").exists());
        assert!(meta.join("lsp/ice/target").exists());
        assert!(!meta.join("lsp/gone").exists());
    }

    #[test]
    fn the_sweep_keeps_the_hook_markers_in_step_with_the_state() {
        let (dir, meta) = world();
        std::fs::create_dir_all(meta.join("lsp-optin")).unwrap();
        for ws in ["ice", "plain"] {
            std::fs::write(meta.join("lsp-optin").join(ws), b"").unwrap();
        }
        let pool = handle(
            LspSection::default().with_provider_servers(crate::providers::PROVIDERS),
            dir.path(),
            &meta,
        );

        let _stopped = pool.sweep();

        assert!(meta.join("lsp-optin/live").exists());
        assert!(!meta.join("lsp-optin/ice").exists());
        assert!(!meta.join("lsp-optin/plain").exists());
    }

    #[test]
    fn status_lists_who_opted_in_and_the_bounds() {
        let (dir, meta) = world();
        let pool = handle(
            LspSection::default().with_provider_servers(crate::providers::PROVIDERS),
            dir.path(),
            &meta,
        );

        let reply = answer(&pool, Call::Status, b"");

        let body: Value = serde_json::from_str(&reply.body).unwrap();
        assert_eq!(body["optedIn"], json!(["live"]));
        assert_eq!(body["maxServers"], json!(2));
        assert_eq!(body["onFull"], json!("refuse"));
        assert_eq!(body["idleTimeoutSeconds"], json!(180));
    }

    #[test]
    fn a_scan_takes_source_files_and_markers_and_skips_build_folders() {
        let (dir, _meta) = world();
        let repo = dir.path().join("live/repo");
        std::fs::create_dir_all(repo.join("target/debug")).unwrap();
        std::fs::write(repo.join("target/debug/gen.rs"), "x").unwrap();
        std::fs::write(repo.join("src/notes.md"), "x").unwrap();
        let section = LspSection::default().with_provider_servers(crate::providers::PROVIDERS);
        let entry = section.server("rust").unwrap();

        let scan = scan_tree(&repo, entry, &section).unwrap();

        assert_eq!(
            scan.keys()
                .map(|path| path.strip_prefix(&repo).unwrap().to_owned())
                .collect::<Vec<_>>(),
            [PathBuf::from("Cargo.toml"), PathBuf::from("src/lib.rs")]
        );
    }

    #[test]
    fn a_project_over_the_file_cap_is_not_scanned() {
        let (dir, _meta) = world();
        let repo = dir.path().join("live/repo");
        let section = LspSection {
            watch_max_files: 1,
            ..LspSection::default().with_provider_servers(crate::providers::PROVIDERS)
        };
        let entry = section.server("rust").unwrap();

        assert_eq!(scan_tree(&repo, entry, &section), None);
    }

    #[test]
    fn a_folder_size_counts_every_file() {
        let (dir, _meta) = world();
        std::fs::write(dir.path().join("live/repo/src/more.rs"), "12345").unwrap();

        assert_eq!(dir_bytes(&dir.path().join("live/repo/src")), 12 + 5);
    }
}
