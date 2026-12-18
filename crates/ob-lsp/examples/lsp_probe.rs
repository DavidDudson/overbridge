//! Measures one language server on a real worktree: cold start, warm query latency, diagnostics latency, idle memory and CPU.
//!
//! `lsp_probe <server> <root> <file> <symbol> [idle-seconds]`. It prints one JSON object. A `.ts`, `.tsx`, `.js` or
//! `.jsx` file is taken for a typescript-language-server (started with `--stdio`, syntax-only mode off, counted ready once
//! `initialize` is answered); `PROBE_TSSERVER` names a `tsserver.js` to use when the root has no `node_modules/typescript`.
//! `PROBE_ARGS` replaces the server's arguments (`--lsp --stdio` for the native TypeScript compiler's server). Any other
//! file is taken for rust-analyzer. The numbers in `docs/spikes/lsp-slice.md` come from this program.

use std::error::Error;
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::time::{Duration, Instant};

use ob_lsp::{Client, ClientError, file_uri};
use serde_json::{Value, json};

const START_DEADLINE: Duration = Duration::from_mins(15);
const QUERY_DEADLINE: Duration = Duration::from_secs(30);
const QUERIES: usize = 20;
const DEFAULT_IDLE_SECONDS: u64 = 10;
const BROKEN_RUST: &str = "\nfn lsp_probe_broken() -> u32 { \"text\" }\n";
const BROKEN_TS: &str = "\nconst lspProbeBroken: number = \"text\";\n";
const PAGE_KIB: u64 = 4;

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn percentile(sorted: &[f64], fraction: f64) -> f64 {
    let last = sorted.len().saturating_sub(1);
    let position = (fraction * f64::from(u32::try_from(last).unwrap_or(0))).round();
    let index = format!("{position:.0}").parse::<usize>().unwrap_or(0);

    sorted.get(index).copied().unwrap_or(0.0)
}

/// Resident set in MiB of `pid` and every descendant, read from /proc.
fn rss_mib(pid: u32) -> f64 {
    let mut total_kib = 0_u64;
    let mut queue = vec![pid];

    while let Some(next) = queue.pop() {
        let status = fs::read_to_string(format!("/proc/{next}/status")).unwrap_or_default();
        total_kib = total_kib.saturating_add(
            status
                .lines()
                .find_map(|line| line.strip_prefix("VmRSS:"))
                .and_then(|rest| rest.split_whitespace().next())
                .and_then(|number| number.parse::<u64>().ok())
                .unwrap_or(0),
        );
        let children =
            fs::read_to_string(format!("/proc/{next}/task/{next}/children")).unwrap_or_default();
        queue.extend(
            children
                .split_whitespace()
                .filter_map(|child| child.parse::<u32>().ok()),
        );
    }

    f64::from(u32::try_from(total_kib).unwrap_or(u32::MAX)) / 1024.0
}

/// User plus system CPU ticks of `pid` and its descendants.
fn cpu_ticks(pid: u32) -> u64 {
    let mut total = 0_u64;
    let mut queue = vec![pid];

    while let Some(next) = queue.pop() {
        let stat = fs::read_to_string(format!("/proc/{next}/stat")).unwrap_or_default();
        let after_name = stat.rsplit_once(')').map_or("", |(_, rest)| rest);
        let fields: Vec<&str> = after_name.split_whitespace().collect();
        let user = fields
            .get(11)
            .and_then(|field| field.parse::<u64>().ok())
            .unwrap_or(0);
        let system = fields
            .get(12)
            .and_then(|field| field.parse::<u64>().ok())
            .unwrap_or(0);
        total = total.saturating_add(user).saturating_add(system);
        let children =
            fs::read_to_string(format!("/proc/{next}/task/{next}/children")).unwrap_or_default();
        queue.extend(
            children
                .split_whitespace()
                .filter_map(|child| child.parse::<u32>().ok()),
        );
    }

    total
}

/// Which server family the file belongs to.
#[derive(Clone, Copy)]
enum Kind {
    Rust,
    TypeScript,
}

impl Kind {
    fn of(file: &Path) -> Self {
        match file.extension().and_then(|item| item.to_str()) {
            Some("ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs") => Self::TypeScript,
            _ => Self::Rust,
        }
    }

    fn args(self) -> Vec<String> {
        match (self, std::env::var("PROBE_ARGS")) {
            (_, Ok(words)) => words.split_whitespace().map(str::to_owned).collect(),
            (Self::Rust, Err(_)) => Vec::new(),
            (Self::TypeScript, Err(_)) => vec!["--stdio".to_owned()],
        }
    }

    fn options(self) -> Value {
        match self {
            Self::Rust => {
                json!({"checkOnSave": false, "cargo": {"targetDir": true}, "files": {"watcher": "server"}})
            }
            Self::TypeScript => std::env::var("PROBE_TSSERVER").map_or_else(
                |_| json!({"tsserver": {"useSyntaxServer": "never"}}),
                |path| json!({"tsserver": {"useSyntaxServer": "never", "path": path}}),
            ),
        }
    }

    fn language_id(self, file: &Path) -> &'static str {
        match (self, file.extension().and_then(|item| item.to_str())) {
            (Self::Rust, _) => "rust",
            (Self::TypeScript, Some("tsx")) => "typescriptreact",
            (Self::TypeScript, Some("jsx")) => "javascriptreact",
            (Self::TypeScript, Some("js" | "mjs" | "cjs")) => "javascript",
            (Self::TypeScript, _) => "typescript",
        }
    }

    const fn broken_line(self) -> &'static str {
        match self {
            Self::Rust => BROKEN_RUST,
            Self::TypeScript => BROKEN_TS,
        }
    }

    /// Wait until the server may be asked: rust-analyzer says so, the TypeScript server is trusted after its handshake.
    fn settle(self, client: &mut Client) -> Result<(), ClientError> {
        match self {
            Self::Rust => client.wait_ready(START_DEADLINE).map(|_| ()),
            Self::TypeScript => {
                client.assume_ready();
                Ok(())
            }
        }
    }
}

fn position_of(text: &str, symbol: &str) -> Option<(usize, usize)> {
    text.lines().enumerate().find_map(|(line, content)| {
        content.find(symbol).map(|column| {
            let utf16: usize = content
                .get(..column)
                .map_or(0, |head| head.encode_utf16().count());
            (line, utf16)
        })
    })
}

fn timed(client: &mut Client, method: &str, params: &Value) -> Result<(f64, Value), ClientError> {
    let start = Instant::now();
    let answer = client.request(method, params, QUERY_DEADLINE)?;

    Ok((millis(start.elapsed()), answer))
}

fn run(args: &[String]) -> Result<Value, Box<dyn Error>> {
    let [server, root_arg, file_arg, symbol, rest @ ..] = args else {
        return Err("usage: lsp_probe <server> <root> <file> <symbol> [idle-seconds]".into());
    };
    let idle_seconds = rest
        .first()
        .and_then(|text| text.parse::<u64>().ok())
        .unwrap_or(DEFAULT_IDLE_SECONDS);
    let root = fs::canonicalize(root_arg)?;
    let file = fs::canonicalize(file_arg)?;
    let text = fs::read_to_string(&file)?;
    let uri = file_uri(&file);
    let (line, character) = position_of(&text, symbol).ok_or("symbol not found in file")?;

    let kind = Kind::of(&file);
    let started = Instant::now();
    let args = kind.args();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut client = Client::spawn(server, &words, &root)?;
    client.initialize(&root, &kind.options(), START_DEADLINE)?;
    let initialized_ms = millis(started.elapsed());
    kind.settle(&mut client)?;
    let ready_ms = millis(started.elapsed());

    let open = json!({"textDocument": {"uri": uri, "languageId": kind.language_id(&file), "version": 1, "text": text}});
    client.notify("textDocument/didOpen", &open)?;

    let mut symbol_ms = Vec::new();
    let mut definition_ms = Vec::new();
    let mut symbol_hits = 0_usize;
    for _ in 0..QUERIES {
        let (elapsed, answer) = timed(&mut client, "workspace/symbol", &json!({"query": symbol}))?;
        symbol_hits = answer.as_array().map_or(0, Vec::len);
        symbol_ms.push(elapsed);
        let position = json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": character}});
        definition_ms.push(timed(&mut client, "textDocument/definition", &position)?.0);
    }
    symbol_ms.sort_by(f64::total_cmp);
    definition_ms.sort_by(f64::total_cmp);

    let (outline_ms, outline) = timed(
        &mut client,
        "textDocument/documentSymbol",
        &json!({"textDocument": {"uri": uri}}),
    )?;
    let outline_len = outline.as_array().map_or(0, Vec::len);

    let edit_start = Instant::now();
    let changed = format!("{text}{}", kind.broken_line());
    let change =
        json!({"textDocument": {"uri": uri, "version": 2}, "contentChanges": [{"text": changed}]});
    client.notify("textDocument/didChange", &change)?;
    let mut diagnostics_ms = None;
    while edit_start.elapsed() < Duration::from_secs(30) {
        client.pump(Duration::from_millis(50))?;
        let found = client.diagnostics(&uri).is_some_and(|(items, _)| {
            items
                .iter()
                .any(|item| item.get("severity").and_then(Value::as_u64) == Some(1))
        });
        if found {
            diagnostics_ms = Some(millis(edit_start.elapsed()));
            break;
        }
    }

    kind.settle(&mut client)?;
    let pid = client.pid();
    let rss_busy = rss_mib(pid);
    let ticks_before = cpu_ticks(pid);
    let window = Instant::now();
    while window.elapsed() < Duration::from_secs(idle_seconds) {
        client.pump(Duration::from_millis(250))?;
    }
    let ticks_after = cpu_ticks(pid);
    let idle_cpu_percent =
        f64::from(u32::try_from(ticks_after.saturating_sub(ticks_before)).unwrap_or(u32::MAX))
            / 100.0
            / window.elapsed().as_secs_f64()
            * 100.0;
    let rss_idle = rss_mib(pid);
    client.shutdown(Duration::from_secs(10));

    Ok(json!({
        "root": root.display().to_string(),
        "initializeMs": initialized_ms,
        "coldToReadyMs": ready_ms,
        "workspaceSymbol": {"p50Ms": percentile(&symbol_ms, 0.5), "p95Ms": percentile(&symbol_ms, 0.95), "hits": symbol_hits},
        "definition": {"p50Ms": percentile(&definition_ms, 0.5), "p95Ms": percentile(&definition_ms, 0.95)},
        "documentSymbolMs": outline_ms,
        "documentSymbolCount": outline_len,
        "diagnosticsAfterEditMs": diagnostics_ms,
        "rssAfterReadyMiB": rss_busy,
        "rssIdleMiB": rss_idle,
        "idleCpuPercent": idle_cpu_percent,
        "idleWindowSeconds": idle_seconds,
        "pageKiB": PAGE_KIB,
    }))
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let report = run(&args)?;
    let mut out = std::io::stdout();
    writeln!(out, "{report:#}")?;

    Ok(())
}
