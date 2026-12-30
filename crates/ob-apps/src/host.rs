//! The machine an app runs on: [`Procs`], [`Probe`], [`Shell`], [`Pace`] and the real [`System`].

use std::cell::Cell;
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use rustls::crypto::CryptoProvider;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use url::{Position, Url};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ready {
    /// Any answer to a GET, with `{port}` filled in.
    Http(String),
    /// The app's own port when `None`.
    Tcp(Option<u16>),
}

pub trait Procs {
    /// A zombie does not count.
    fn alive(&self, pid: u32) -> bool;
    fn cwd(&self, pid: u32) -> Option<PathBuf>;
    fn group_alive(&self, pgid: u32) -> bool;
    /// `SIGKILL` when `kill`, else `SIGTERM`.
    fn signal_group(&self, pgid: u32, kill: bool);
}

pub trait Probe {
    fn port_free(&self, port: u16) -> bool;
    fn ready(&self, ready: &Ready, port: Option<u16>) -> bool;
}

pub trait Shell {
    /// Through `sh -c`: the exit code and, with no `log`, what it printed (stderr, else stdout); none when it could not start.
    fn run(&self, cmd: &str, cwd: &Path, log: Option<&Path>) -> Option<(i32, String)>;
    /// Through `sh -c`, in a process group of its own, output to `log`.
    fn spawn(&self, cmd: &str, cwd: &Path, log: &Path) -> Option<u32>;
}

pub trait Pace {
    fn sleep_ms(&self, ms: u64);
    fn now_ms(&self) -> u64;
    fn open_browser(&self, url: &str);
}

pub trait Host: Procs + Probe + Shell + Pace {}

impl<T: Procs + Probe + Shell + Pace> Host for T {}

#[derive(Debug, Clone, Copy, Default)]
pub struct System;

fn pid_of(count: u32) -> Option<rustix::process::Pid> {
    rustix::process::Pid::from_raw(i32::try_from(count).ok()?)
}

impl Procs for System {
    fn cwd(&self, pid: u32) -> Option<PathBuf> {
        if Path::new("/proc/self").exists() {
            return std::fs::read_link(format!("/proc/{pid}/cwd")).ok();
        }
        let out = Command::new("lsof")
            .args(["-a", "-d", "cwd", "-Fn", "-p", &pid.to_string()])
            .stderr(Stdio::null())
            .output()
            .ok()?;

        String::from_utf8_lossy(&out.stdout)
            .lines()
            .find_map(|line| line.strip_prefix('n'))
            .map(PathBuf::from)
    }

    fn alive(&self, pid: u32) -> bool {
        ob_fs::liveness::pid_alive(pid)
    }

    fn group_alive(&self, pgid: u32) -> bool {
        pid_of(pgid).is_some_and(|part| rustix::process::test_kill_process_group(part).is_ok())
    }

    fn signal_group(&self, pgid: u32, kill: bool) {
        let signal = if kill {
            rustix::process::Signal::KILL
        } else {
            rustix::process::Signal::TERM
        };

        if let Some(part) = pid_of(pgid) {
            // a group that is already gone is the goal
            rustix::process::kill_process_group(part, signal).unwrap_or_default();
        }
    }
}

impl Probe for System {
    fn port_free(&self, port: u16) -> bool {
        TcpListener::bind(("127.0.0.1", port)).is_ok()
            && TcpListener::bind((Ipv6Addr::LOCALHOST, port))
                .map_or_else(|error| error.kind() != ErrorKind::AddrInUse, |_| true)
    }

    fn ready(&self, ready: &Ready, port: Option<u16>) -> bool {
        match ready {
            Ready::Http(url) => http_answers(&with_port(url, port)),
            Ready::Tcp(own) => own.or(port).is_some_and(|part| {
                TcpStream::connect_timeout(
                    &SocketAddr::from(([127, 0, 0, 1], part)),
                    Duration::from_secs(1),
                )
                .is_ok()
            }),
        }
    }
}

impl Shell for System {
    fn run(&self, cmd: &str, cwd: &Path, log: Option<&Path>) -> Option<(i32, String)> {
        let mut ch = Command::new("sh");

        ch.args(["-c", cmd]).current_dir(cwd).stdin(Stdio::null());

        let Some(path) = log else {
            let out = ch.output().ok()?;
            let text = |byte: &[u8]| String::from_utf8_lossy(byte).trim().to_owned();
            let (stderr, stdout) = (text(&out.stderr), text(&out.stdout));

            return Some((
                out.status.code().unwrap_or(-1),
                if stderr.is_empty() { stdout } else { stderr },
            ));
        };
        let file = open_log_append(path)?;

        ch.stdout(file.try_clone().ok()?).stderr(file);

        ch.status()
            .ok()
            .map(|item| (item.code().unwrap_or(-1), String::new()))
    }

    fn spawn(&self, cmd: &str, cwd: &Path, log: &Path) -> Option<u32> {
        use std::os::unix::process::CommandExt as _;

        let file = open_log_append(log)?;
        let child = Command::new("sh")
            .args(["-c", cmd])
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(file.try_clone().ok()?)
            .stderr(file)
            .process_group(0)
            .spawn()
            .ok()?;

        // detached: the app outlives this process, and a zombie is the init's to reap
        Some(child.id())
    }
}

impl Pace for System {
    fn sleep_ms(&self, ms: u64) {
        // the real clock of a command that waits on an app it started: the callers bound every wait
        ob_fs::Pace::pause(&ob_fs::SystemPace, Duration::from_millis(ms));
    }

    fn now_ms(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |span| {
                u64::try_from(span.as_millis()).unwrap_or(u64::MAX)
            })
    }

    fn open_browser(&self, url: &str) {
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };

        // best effort: no opener installed is fine
        Command::new(opener)
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_or_default(drop);
    }
}

fn open_log_append(log: &Path) -> Option<std::fs::File> {
    std::fs::OpenOptions::new().append(true).open(log).ok()
}

/// `url` as an HTTP or HTTPS page. An empty port (no port known to fill in) is no page, where [`Url`] would read the default.
fn http_page(url: &str) -> Option<Url> {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))?;
    let authority = rest.split(['/', '?', '#']).next()?;

    (!authority.ends_with(':'))
        .then(|| Url::parse(url).ok())
        .flatten()
}

/// Any status within a second counts; a redirect is not followed.
fn http_answers(url: &str) -> bool {
    let Some(page) = http_page(url) else {
        return false;
    };
    let authority = &page[Position::BeforeHost..Position::AfterPort];
    let path = &page[Position::BeforePath..Position::AfterQuery];
    let request = format!("GET {path} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n");
    let found = page.socket_addrs(|| None).unwrap_or_default();

    if page.scheme() == "http" {
        return any_answers(&found, |stream| exchange(stream, &request).unwrap_or(false));
    }

    client_config(system_roots())
        .and_then(|config| https_answers(&page, &found, &request, &config))
        .unwrap_or_else(|| curl_answers(url))
}

/// `curl` accepts what rustls refuses (a trusted self-signed certificate marked as a CA) and resolves `*.localhost`.
fn curl_answers(url: &str) -> bool {
    Command::new("curl")
        .args([
            "--silent",
            "--output",
            "/dev/null",
            "--max-time",
            "1",
            "--",
            url,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// The certificates this machine trusts, a locally installed development CA included.
fn system_roots() -> RootCertStore {
    let mut roots = RootCertStore::empty();

    roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    roots
}

#[expect(
    deprecated,
    reason = "the ring provider reqwest already brings; the other one is a C build"
)]
fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn client_config(roots: RootCertStore) -> Option<Arc<ClientConfig>> {
    let builder = ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .ok()?;

    Some(Arc::new(
        builder.with_root_certificates(roots).with_no_client_auth(),
    ))
}

/// `None` when this cannot judge: the name did not resolve, or TLS refused what answered.
fn https_answers(
    page: &Url,
    addrs: &[SocketAddr],
    request: &str,
    config: &Arc<ClientConfig>,
) -> Option<bool> {
    let host = page.host_str()?.trim_matches(['[', ']']).to_owned();
    let name = ServerName::try_from(host).ok()?;
    let refused = Cell::new(addrs.is_empty());
    let answered = any_answers(addrs, |stream| {
        ClientConnection::new(Arc::clone(config), name.clone())
            .map_err(std::io::Error::other)
            .and_then(|session| exchange(StreamOwned::new(session, stream), request))
            .unwrap_or_else(|error| {
                let tls = error
                    .get_ref()
                    .is_some_and(<dyn std::error::Error + Send + Sync>::is::<rustls::Error>);

                refused.set(refused.get() || tls);
                false
            })
    });

    (answered || !refused.get()).then_some(answered)
}

/// A name can resolve to both loopbacks while the app listens on one.
fn any_answers(addrs: &[SocketAddr], ask: impl Fn(TcpStream) -> bool) -> bool {
    addrs.iter().any(|addr| connect(*addr).is_some_and(&ask))
}

/// Connected, with every read and write bounded to a second.
fn connect(addr: SocketAddr) -> Option<TcpStream> {
    let second = Duration::from_secs(1);
    let stream = TcpStream::connect_timeout(&addr, second).ok()?;

    stream.set_read_timeout(Some(second)).unwrap_or_default();
    stream.set_write_timeout(Some(second)).unwrap_or_default();
    Some(stream)
}

/// Whether anything comes back for `request`.
fn exchange(mut stream: impl Read + Write, request: &str) -> std::io::Result<bool> {
    let mut first = [0_u8; 1];

    stream.write_all(request.as_bytes())?;
    Ok(stream.read(&mut first)? > 0)
}

#[must_use]
pub fn with_port(text: &str, port: Option<u16>) -> String {
    // built in two pieces: a literal `{port}` reads as a format string to clippy

    text.replace(
        ["{", "port}"].concat().as_str(),
        &port.map_or_default(|part| part.to_string()),
    )
}

#[cfg(test)]
mod tests {
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair as _};
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};

    use super::*;

    #[test]
    fn a_ready_url_with_no_port_to_fill_in_names_no_page() {
        let cases = [
            ("http://localhost:3000/up", Some(Some(3000))),
            ("http://localhost/up", Some(Some(80))),
            ("http://localhost:/up", None),
            ("http://localhost:", None),
            ("https://localhost/up", Some(Some(443))),
            ("ftp://localhost/up", None),
            ("http://[::1]/", Some(Some(80))),
        ];

        for (url, port) in cases {
            let found = http_page(url).map(|page| page.port_or_known_default());

            assert_eq!(found, port, "{url}");
        }
    }

    #[test]
    fn a_bracketed_host_with_no_port_is_reached_on_80() {
        let found = http_page("http://[::1]/").and_then(|page| page.socket_addrs(|| None).ok());

        assert_eq!(
            found,
            Some(vec![SocketAddr::from((Ipv6Addr::LOCALHOST, 80))])
        );
    }

    #[test]
    fn a_later_address_answers_when_the_first_refuses() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();

            stream.read(&mut [0_u8; 64]).unwrap_or_default();
            stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n").unwrap();
        });
        let addrs = [
            SocketAddr::from((Ipv6Addr::LOCALHOST, port)),
            SocketAddr::from(([127, 0, 0, 1], port)),
        ];

        assert!(any_answers(&addrs, |stream| exchange(
            stream,
            "GET / HTTP/1.1\r\n\r\n"
        )
        .unwrap_or(false)));
        server.join().unwrap();
    }

    fn serve_404(server: &Arc<rustls::ServerConfig>, stream: TcpStream) {
        let session = rustls::ServerConnection::new(Arc::clone(server)).unwrap();
        let mut tls = StreamOwned::new(session, stream);

        // the client that distrusts the certificate ends the handshake
        if tls.read(&mut [0_u8; 256]).is_ok() {
            tls.write_all(b"HTTP/1.1 404 Not Found\r\n\r\n").unwrap();
        }
    }

    /// One DER value: tag, length, content.
    fn der(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
        let body = parts.concat();
        let [high, low] = u16::try_from(body.len()).unwrap().to_be_bytes();
        let length = match body.len() {
            0..=127 => vec![low],
            128..=255 => vec![0x81, low],
            _ => vec![0x82, high, low],
        };

        [vec![tag], length, body].concat()
    }

    /// A certificate for `localhost` with a key made now, so the repo holds neither.
    fn self_signed_localhost(ca: bool) -> (CertificateDer<'static>, PrivateKeyDer<'static>) {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let algorithm = der(0x30, &[&der(0x06, &[&[0x2b, 0x65, 0x70]])]);
        let common_name = der(
            0x30,
            &[&der(0x06, &[&[0x55, 0x04, 0x03]]), &der(0x0c, &[b"test"])],
        );
        let name = der(0x30, &[&der(0x31, &[&common_name])]);
        let validity = der(
            0x30,
            &[
                &der(0x17, &[b"200101000000Z"]),
                &der(0x18, &[b"99991231235959Z"]),
            ],
        );
        let public = der(0x03, &[&[0], pair.public_key().as_ref()]);
        let alt_names = der(0x30, &[&der(0x82, &[b"localhost"])]);
        let extension = der(
            0x30,
            &[
                &der(0x06, &[&[0x55, 0x1d, 0x11]]),
                &der(0x04, &[&alt_names]),
            ],
        );
        // `openssl req -x509` marks its certificate a CA
        let is_ca = der(0x30, &[&der(0x01, &[&[if ca { 0xff } else { 0 }]])]);
        let constraints = der(
            0x30,
            &[&der(0x06, &[&[0x55, 0x1d, 0x13]]), &der(0x04, &[&is_ca])],
        );
        let body = der(
            0x30,
            &[
                &der(0xa0, &[&der(0x02, &[&[2]])]),
                &der(0x02, &[&[1]]),
                &algorithm,
                &name,
                &validity,
                &name,
                &der(0x30, &[&algorithm, &public]),
                &der(0xa3, &[&der(0x30, &[&extension, &constraints])]),
            ],
        );
        let signature = der(0x03, &[&[0], pair.sign(&body).as_ref()]);
        let cert = der(0x30, &[&body, &algorithm, &signature]);

        (
            CertificateDer::from(cert),
            PrivateKeyDer::try_from(pkcs8.as_ref().to_vec()).unwrap(),
        )
    }

    /// What the probe makes of a server holding a certificate, when it trusts that certificate or nothing.
    #[expect(
        clippy::fn_params_excessive_bools,
        clippy::unwrap_in_result,
        reason = "a test helper: each case is a row of the table below, and a broken setup must fail"
    )]
    fn probed(ca: bool, trust: bool) -> Option<bool> {
        let (cert, key) = self_signed_localhost(ca);
        let server = Arc::new(
            rustls::ServerConfig::builder_with_provider(provider())
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(vec![cert.clone()], key)
                .unwrap(),
        );
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let serving = std::thread::spawn(move || {
            serve_404(&server, listener.accept().unwrap().0);
        });
        let page = http_page(&format!("https://localhost:{port}/up")).unwrap();
        let addrs = [SocketAddr::from(([127, 0, 0, 1], port))];
        let mut roots = RootCertStore::empty();

        if trust {
            roots.add(cert).unwrap();
        }
        let config = client_config(roots).unwrap();
        let answered = https_answers(&page, &addrs, "GET /up HTTP/1.1\r\n\r\n", &config);

        serving.join().unwrap();
        answered
    }

    #[test]
    fn an_https_app_is_judged_in_process_unless_its_certificate_is_refused() {
        for (ca, trust, expected) in [
            (false, true, Some(true)),
            (false, false, None),
            (true, true, None),
        ] {
            assert_eq!(probed(ca, trust), expected, "ca {ca}, trust {trust}");
        }
    }
}
