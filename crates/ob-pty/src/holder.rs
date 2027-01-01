//! A detached holder per hosted session owns the terminal, so the host (obd) can restart. obd talks to it through
//! [`Holders`] and finds the survivors with [`adopt_all`].
//!
//! Wire: the [`ob_frame`] attach frames (tag 0 output, the first one the replay; tag 1 exit), plus a hello (tag 2,
//! the child's pid) from the holder, and input (tag 10), size (tag 11) and signal (tag 12) from the owner.
//!
//! A holder leaves once its child has exited and an owner was told, or after [`LINGER`] with nobody to tell.

use std::fs;
use std::io::{self, BufRead, Read, Write};
use std::net::Shutdown;
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ob_frame::{TAG_EXIT, TAG_OUTPUT, encode, parse};
use serde::Deserialize;
use serde_json::json;

use crate::backend::{Backend, Control, ExitInfo, Signal, Spawned, Waiter};
use crate::daemon::bind;
use crate::error::Failure;
use crate::quiet::quiet;
use crate::session::{Attachment, Event, Session};
use crate::spec::{Size, Spawn};

const TAG_HELLO: u8 = 2;
const TAG_INPUT: u8 = 10;
const TAG_RESIZE: u8 = 11;
const TAG_SIGNAL: u8 = 12;
const HEADER: usize = 5;
pub const LINGER: Duration = Duration::from_secs(600);
const START_WAIT: Duration = Duration::from_secs(10);
const HELLO_WAIT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(20);
/// Resets the terminal before a redialled holder replays what is already shown.
const RESET: &[u8] = b"\x1bc";
const READ_CHUNK: usize = 16 * 1024;

/// A hash of id and time: the socket path stays short whatever the id, and a leaving holder never removes its
/// replacement's files.
fn unique_stem(id: &str) -> String {
    let hash = id.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |acc, byte| {
        (acc ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());

    format!("{:08x}{:x}", hash & 0xffff_ffff, nanos & 0xffff_ffff_ffff)
}

fn sock_path(dir: &Path, stem: &str) -> PathBuf {
    dir.join(format!("{stem}.sock"))
}

fn id_path(dir: &Path, stem: &str) -> PathBuf {
    dir.join(format!("{stem}.id"))
}

fn spec_path(dir: &Path, stem: &str) -> PathBuf {
    dir.join(format!("{stem}.spec"))
}

fn err_path(dir: &Path, stem: &str) -> PathBuf {
    dir.join(format!("{stem}.err"))
}

/// Where holder `stem` records the build it runs; removed with the holder's other files.
#[must_use]
pub fn version_path(dir: &Path, stem: &str) -> PathBuf {
    dir.join(format!("{stem}.ver"))
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whole frames from a stream, whatever the chunking.
struct Wire {
    stream: UnixStream,
    buf: Vec<u8>,
}

impl Wire {
    const fn new(stream: UnixStream) -> Self {
        Self {
            stream,
            buf: Vec::new(),
        }
    }

    /// None when the peer has gone.
    fn next(&mut self) -> io::Result<Option<(u8, Vec<u8>)>> {
        loop {
            let (frames, _) = parse(&self.buf);
            if let Some(first) = frames.first() {
                let frame = (first.tag, first.payload.to_vec());
                let len = first.payload.len().saturating_add(HEADER);
                self.buf.drain(..len.min(self.buf.len()));
                return Ok(Some(frame));
            }
            let mut chunk = vec![0_u8; READ_CHUNK];
            let got = self.stream.read(&mut chunk)?;
            if got == 0 {
                return Ok(None);
            }
            self.buf.extend(chunk.get(..got).unwrap_or_default());
        }
    }
}

fn exit_payload(info: &ExitInfo) -> Vec<u8> {
    json!({ "code": info.code, "signal": info.signal })
        .to_string()
        .into_bytes()
}

#[derive(Deserialize)]
struct ExitBody {
    code: Option<i32>,
    signal: Option<String>,
}

#[derive(Deserialize)]
struct SizeBody {
    rows: u16,
    cols: u16,
}

fn serve_owner(session: &Arc<Session>, stream: UnixStream, told: &Sender<()>) -> io::Result<()> {
    let attached = session.attach();
    let mut out = stream.try_clone()?;
    out.write_all(&encode(
        TAG_HELLO,
        json!({ "pid": session.pid() }).to_string().as_bytes(),
    ))?;
    // sent even when empty: a redialled owner takes the first output frame for the replay
    out.write_all(&encode(TAG_OUTPUT, &attached.replay))?;
    let driven = Arc::clone(session);
    thread::Builder::new()
        .name("ob-holder-in".into())
        .spawn(move || drive(&driven, stream))?;
    let served = (|| {
        while let Ok(event) = attached.events.recv() {
            match event {
                Event::Output(bytes) => out.write_all(&encode(TAG_OUTPUT, &bytes))?,
                Event::Exit(info) => {
                    out.write_all(&encode(TAG_EXIT, &exit_payload(&info)))?;
                    told.send(()).unwrap_or(());
                    break;
                }
            }
        }
        io::Result::Ok(())
    })();
    // a dropped attachment has no exit frame: close so the owner reads EOF instead of waiting. Only our side, so
    // input and sizes it sends before it redials are still read.
    drop(out.shutdown(Shutdown::Write));

    served
}

fn drive(session: &Session, stream: UnixStream) {
    let mut wire = Wire::new(stream);
    while let Ok(Some((tag, payload))) = wire.next() {
        match tag {
            TAG_INPUT => drop(session.write(&payload)),
            TAG_RESIZE => {
                if let Ok(body) = serde_json::from_slice::<SizeBody>(&payload) {
                    drop(session.resize(Size {
                        rows: body.rows,
                        cols: body.cols,
                    }));
                }
            }
            TAG_SIGNAL => {
                let signal = if payload == b"kill" {
                    Signal::Kill
                } else {
                    Signal::Term
                };
                drop(session.signal(signal));
            }
            _ => {}
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Holding<'a> {
    pub dir: &'a Path,
    pub stem: &'a str,
    pub size: Size,
    pub scrollback: usize,
    pub linger: Duration,
}

/// Removes its files once the child has exited and an owner was told, or the linger passed.
///
/// # Errors
/// The spec cannot be read or the socket bound. A child that cannot start is written to the `.err` file the owner
/// is waiting for.
pub fn hold(backend: &dyn Backend, hold: &Holding<'_>) -> io::Result<()> {
    let Holding {
        dir,
        stem,
        size,
        scrollback,
        linger,
    } = *hold;
    let refuse = |reason: String| drop(fs::write(err_path(dir, stem), reason));
    let spec: Spawn = fs::read(spec_path(dir, stem))
        .map_err(io::Error::other)
        .and_then(|bytes| serde_json::from_slice(&bytes).map_err(io::Error::other))
        .inspect_err(|err| refuse(err.to_string()))?;
    drop(fs::remove_file(spec_path(dir, stem)));
    let session = Session::start(backend, &spec, size, scrollback).map_err(|err| {
        refuse(err.to_string());
        io::Error::other(err)
    })?;
    let sock = sock_path(dir, stem);
    let listener = bind(&sock).inspect_err(|err| {
        refuse(err.to_string());
        drop(session.signal(Signal::Kill));
    })?;
    let (told, was_told) = channel();
    let watching = session.attach();
    let serving = Arc::clone(&session);
    thread::Builder::new()
        .name("ob-holder-accept".into())
        .spawn(move || accept(&listener, &serving, &told))?;
    // wait for the exit, then for an owner to hear it (or the linger)
    wait_for_exit(&session, watching);
    was_told.recv_timeout(linger).unwrap_or(());
    drop(fs::remove_file(&sock));
    drop(fs::remove_file(id_path(dir, stem)));
    drop(fs::remove_file(version_path(dir, stem)));

    Ok(())
}

/// A watcher that fell behind is dropped like any client, which says nothing about the child: it attaches again.
fn wait_for_exit(session: &Session, mut watching: Attachment) {
    loop {
        match watching.events.recv() {
            Ok(Event::Exit(_)) => return,
            Ok(Event::Output(_)) => {}
            Err(_) => watching = session.attach(),
        }
    }
}

fn accept(listener: &UnixListener, session: &Arc<Session>, told: &Sender<()>) {
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let (session, told) = (Arc::clone(session), told.clone());
        let started = thread::Builder::new()
            .name("ob-holder-owner".into())
            .spawn(move || drop(serve_owner(&session, stream, &told)));
        drop(started);
    }
}

/// Ends a launched holder that did not start.
pub type Stop = Box<dyn FnOnce() + Send>;

/// The one place that runs a program, so tests start the holder on a thread.
pub trait Launch: Send + Sync {
    /// Detached from the caller.
    ///
    /// # Errors
    /// The I/O error when it cannot be started.
    fn launch(&self, dir: &Path, stem: &str, size: Size, scrollback: usize) -> io::Result<Stop>;
}

/// Terminals live in holders, so they outlive this process.
pub struct Holders {
    dir: PathBuf,
    scrollback: usize,
    launch: Box<dyn Launch>,
    start_wait: Duration,
}

impl std::fmt::Debug for Holders {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Holders")
            .field("dir", &self.dir)
            .finish_non_exhaustive()
    }
}

impl Holders {
    /// `dir` holds the holders' files; `scrollback` is in bytes.
    #[must_use]
    pub fn new(dir: &Path, scrollback: usize, launch: Box<dyn Launch>) -> Self {
        Self {
            dir: dir.to_path_buf(),
            scrollback,
            launch,
            start_wait: START_WAIT,
        }
    }

    /// How long a launched holder has to answer before it is stopped.
    #[must_use]
    pub fn with_start_wait(self, start_wait: Duration) -> Self {
        Self { start_wait, ..self }
    }
}

impl Backend for Holders {
    fn spawn(&self, _spec: &Spawn, _size: Size) -> Result<Spawned, Failure> {
        Err(Failure::Unknown("a holder needs a session id".to_owned()))
    }

    fn spawn_named(&self, id: &str, spec: &Spawn, size: Size) -> Result<Spawned, Failure> {
        let program = spec.program()?.to_owned();
        let fail = |reason: String| Failure::Spawn {
            program: program.clone(),
            reason,
        };
        let stem = unique_stem(id);
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.dir)?;
        drop(fs::remove_file(err_path(&self.dir, &stem)));
        let body = serde_json::to_vec(spec).map_err(io::Error::other)?;
        write_private(&spec_path(&self.dir, &stem), &body)?;
        fs::write(id_path(&self.dir, &stem), id)?;
        let started = start_holder(self, &stem, size, &fail);
        if started.is_err() {
            // a holder that came too late must not be adopted or find its spec
            for gone in [
                spec_path(&self.dir, &stem),
                id_path(&self.dir, &stem),
                version_path(&self.dir, &stem),
                sock_path(&self.dir, &stem),
                err_path(&self.dir, &stem),
            ] {
                drop(fs::remove_file(gone));
            }
        }

        started
    }
}

fn start_holder(
    holders: &Holders,
    stem: &str,
    size: Size,
    fail: &dyn Fn(String) -> Failure,
) -> Result<Spawned, Failure> {
    let stop = holders
        .launch
        .launch(&holders.dir, stem, size, holders.scrollback)
        .map_err(|err| fail(err.to_string()))?;

    await_holder(holders, stem, fail).inspect_err(|_| stop())
}

fn await_holder(
    holders: &Holders,
    stem: &str,
    fail: &dyn Fn(String) -> Failure,
) -> Result<Spawned, Failure> {
    let sock = sock_path(&holders.dir, stem);
    let began = Instant::now();
    loop {
        if let Ok(reason) = fs::read_to_string(err_path(&holders.dir, stem)) {
            drop(fs::remove_file(err_path(&holders.dir, stem)));
            return Err(fail(reason));
        }
        if let Ok(spawned) = connect(&sock) {
            return Ok(spawned);
        }
        if began.elapsed() >= holders.start_wait {
            return Err(fail("the holder did not answer".to_owned()));
        }
        thread::park_timeout(POLL);
    }
}

fn write_private(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(file)?;
    out.write_all(bytes)
}

/// Asks the holder itself: its program runs even when no host is up.
#[must_use]
pub fn held(dir: &Path, id: &str) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };

    entries.flatten().any(|entry| {
        let path = entry.path();
        path.extension().and_then(|ext| ext.to_str()) == Some("id")
            && fs::read_to_string(&path).is_ok_and(|found| found == id)
            && path
                .file_stem()
                .and_then(|name| name.to_str())
                .is_some_and(|stem| UnixStream::connect(sock_path(dir, stem)).is_ok())
    })
}

/// A holder nobody answers for has crashed: its files are removed.
#[must_use]
pub fn adopt_all(dir: &Path) -> Vec<(String, Spawned)> {
    listed(dir)
        .into_iter()
        .filter_map(|holder| adopt(dir, &holder).map(|spawned| (holder.id, spawned)))
        .collect()
}

/// Not yet asked whether it still runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    id: String,
    stem: String,
}

impl Listed {
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// What its files are named after.
    #[must_use]
    pub fn stem(&self) -> &str {
        &self.stem
    }
}

/// Connects to none.
#[must_use]
pub fn listed(dir: &Path) -> Vec<Listed> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };

    entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("id") {
                return None;
            }
            let stem = path.file_stem()?.to_str()?.to_owned();
            let id = fs::read_to_string(&path).ok()?;

            Some(Listed { id, stem })
        })
        .collect()
}

/// A holder nobody answers for has crashed: its files are removed.
#[must_use]
pub fn adopt(dir: &Path, holder: &Listed) -> Option<Spawned> {
    let stem = holder.stem.as_str();
    if let Ok(spawned) = connect(&sock_path(dir, stem)) {
        return Some(spawned);
    }
    let id_file = dir.join(format!("{stem}.id"));
    for gone in [
        sock_path(dir, stem),
        id_file,
        err_path(dir, stem),
        version_path(dir, stem),
    ] {
        drop(fs::remove_file(gone));
    }

    None
}

#[derive(Deserialize)]
struct Hello {
    pid: Option<u32>,
}

/// The holder's frames after its hello, the child's pid and the stream they come over.
fn dial(sock: &Path) -> io::Result<(Wire, Option<u32>, UnixStream)> {
    let stream = UnixStream::connect(sock)?;
    stream.set_read_timeout(Some(HELLO_WAIT))?;
    let mut wire = Wire::new(stream.try_clone()?);
    let hello = match wire.next()? {
        Some((TAG_HELLO, payload)) => {
            serde_json::from_slice::<Hello>(&payload).map_err(io::Error::other)?
        }
        _ => return Err(io::Error::other("the holder did not say hello")),
    };
    stream.set_read_timeout(None)?;

    Ok((wire, hello.pid, stream))
}

/// Only a socket that is gone or refuses says the holder left; any other failure is tried again.
fn dial_again(sock: &Path) -> io::Result<(Wire, Option<u32>, UnixStream)> {
    let began = Instant::now();
    loop {
        thread::park_timeout(POLL);
        match dial(sock) {
            Err(err)
                if !matches!(
                    err.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) && began.elapsed() < START_WAIT => {}
            dialled => return dialled,
        }
    }
}

fn connect(sock: &Path) -> io::Result<Spawned> {
    let (wire, pid, stream) = dial(sock)?;
    let (exit, exited) = channel();
    let shared = Arc::new(Link {
        current: Mutex::new(Conn::new(stream)),
        typing: Mutex::new(()),
    });

    Ok(Spawned {
        pid,
        reader: Box::new(Output {
            sock: sock.to_path_buf(),
            wire,
            stream: Arc::clone(&shared),
            pending: Vec::new(),
            replaying: false,
            exit,
        }),
        writer: Box::new(Input(Arc::clone(&shared))),
        control: Box::new(Steer(shared)),
        waiter: Box::new(Exited(exited)),
    })
}

/// The owner's way to the holder, which a redial replaces.
struct Link {
    current: Mutex<Arc<Conn>>,
    /// Keeps input in order across a redial. Nothing else waits for it: an input write can block for as long as the
    /// child reads nothing.
    typing: Mutex<()>,
}

struct Conn {
    stream: UnixStream,
    /// Keeps frames whole.
    sending: Mutex<()>,
}

impl Conn {
    fn new(stream: UnixStream) -> Arc<Self> {
        Arc::new(Self {
            stream,
            sending: Mutex::new(()),
        })
    }
}

fn send(link: &Link, tag: u8, payload: &[u8]) -> io::Result<()> {
    let _order = (tag == TAG_INPUT).then(|| lock(&link.typing));
    let conn = Arc::clone(&lock(&link.current));
    let _whole = lock(&conn.sending);

    (&conn.stream).write_all(&encode(tag, payload))
}

struct Output {
    sock: PathBuf,
    wire: Wire,
    /// Shared with [`Input`] and [`Steer`], so both follow a redial.
    stream: Arc<Link>,
    pending: Vec<u8>,
    /// The next output frame is a redialled holder's replay.
    replaying: bool,
    exit: Sender<ExitInfo>,
}

impl Output {
    /// What of an output frame clients see.
    fn shown(&mut self, bytes: Vec<u8>) -> Vec<u8> {
        if std::mem::take(&mut self.replaying) {
            quiet(&bytes)
        } else {
            bytes
        }
    }

    /// A holder drops an owner that falls behind, so a stream that ends says nothing about the child.
    fn redial(&mut self) -> io::Result<()> {
        let (wire, _, stream) = dial_again(&self.sock)?;
        self.wire = wire;
        *lock(&self.stream.current) = Conn::new(stream);
        self.pending = RESET.to_vec();
        self.replaying = true;

        Ok(())
    }
}

/// A chunk is a whole frame, so a replay takes one place in a client's queue however large it is.
impl BufRead for Output {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        while self.pending.is_empty() {
            match self.wire.next() {
                Ok(Some((TAG_OUTPUT, bytes))) => self.pending = self.shown(bytes),
                Ok(Some((TAG_EXIT, payload))) => {
                    let body = serde_json::from_slice::<ExitBody>(&payload).ok();
                    drop(self.exit.send(ExitInfo {
                        code: body.as_ref().and_then(|text| text.code),
                        signal: body.and_then(|text| text.signal),
                    }));
                    break;
                }
                Ok(Some(_)) => {}
                Ok(None) | Err(_) if self.redial().is_ok() => {}
                // no exit frame and no holder answering: the child's end is unknown
                Ok(None) | Err(_) => {
                    drop(self.exit.send(ExitInfo {
                        code: None,
                        signal: None,
                    }));
                    break;
                }
            }
        }

        Ok(&self.pending)
    }

    fn consume(&mut self, amount: usize) {
        self.pending.drain(..amount.min(self.pending.len()));
    }
}

impl Read for Output {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let len = self.fill_buf()?.read(buf)?;
        self.consume(len);

        Ok(len)
    }
}

struct Input(Arc<Link>);

impl Write for Input {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        send(&self.0, TAG_INPUT, buf)?;

        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Steer(Arc<Link>);

impl Control for Steer {
    fn resize(&self, size: Size) -> Result<(), Failure> {
        let body = json!({ "rows": size.rows, "cols": size.cols }).to_string();

        Ok(send(&self.0, TAG_RESIZE, body.as_bytes())?)
    }

    fn signal(&self, signal: Signal) -> Result<(), Failure> {
        let name: &[u8] = match signal {
            Signal::Term => b"term",
            Signal::Kill => b"kill",
        };

        Ok(send(&self.0, TAG_SIGNAL, name)?)
    }
}

struct Exited(Receiver<ExitInfo>);

impl Waiter for Exited {
    fn wait(self: Box<Self>) -> ExitInfo {
        self.0.recv().unwrap_or(ExitInfo {
            code: None,
            signal: None,
        })
    }
}
