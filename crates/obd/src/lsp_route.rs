//! The `/lsp` routes of the language server host, with no socket or process.
//!
//! `GET /lsp/status` lists the servers. `POST /lsp/query` asks one: the body names the language, the project root, the
//! protocol method and its parameters, and optionally the file the call is about. The answer always says what state the
//! server is in; a server that is not ready answers `not-ready`, never a partial list.

use std::path::PathBuf;
use std::time::Duration;

use hyper::Method;
use ob_lsp::config::ServerEntry;
use ob_lsp::host::Answer;
use serde::Deserialize;
use serde_json::{Value, json};

/// The path prefix of the routes.
pub const PREFIX: &str = "/lsp";

/// The largest request body: a method, its parameters and a path.
pub const BODY_MAX: usize = 1 << 20;

/// Which call a request is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Call {
    /// `GET /lsp/status`.
    Status,
    /// `POST /lsp/query`.
    Query,
    /// `POST /lsp/diagnostics`.
    Diagnostics,
}

/// `POST /lsp/diagnostics`: the errors the server holds for one file.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticsBody {
    /// The file, an absolute path inside a workspace worktree.
    pub file: PathBuf,
    /// How long to wait for a list published after the call, in milliseconds. Left out, nothing is waited for.
    #[serde(default, rename = "waitMs")]
    pub wait_ms: u32,
}

impl DiagnosticsBody {
    /// The query that finds the server for this file.
    #[must_use]
    pub fn query(&self) -> QueryBody {
        QueryBody {
            lang: None,
            root: None,
            method: "textDocument/publishDiagnostics".into(),
            params: Value::Null,
            file: Some(self.file.clone()),
        }
    }
}

/// `POST /lsp/query`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueryBody {
    /// The language name from the config's server list. Left out, the extension of `file` picks it.
    #[serde(default)]
    pub lang: Option<String>,
    /// The project root, an absolute path. Left out, it is found by walking up from `file` to a root marker.
    pub root: Option<PathBuf>,
    /// The protocol method, for example `workspace/symbol`.
    pub method: String,
    /// The method's parameters.
    #[serde(default)]
    pub params: Value,
    /// The file the call is about, an absolute path the daemon reads and shows the server first. Needed when `root` is left out.
    pub file: Option<PathBuf>,
}

impl QueryBody {
    /// Why the body cannot be served, if it cannot: a path that is not absolute, no place to start from, or a method that is
    /// not plain.
    #[must_use]
    pub fn problem(&self) -> Option<&'static str> {
        if self.root.as_ref().is_some_and(|root| !root.is_absolute()) {
            return Some("root must be an absolute path");
        }
        if self.file.as_ref().is_some_and(|file| !file.is_absolute()) {
            return Some("file must be an absolute path");
        }
        if self.file.is_none() && (self.root.is_none() || self.lang.is_none()) {
            return Some("name a file, or a root and a lang");
        }
        if let (Some(root), Some(file)) = (&self.root, &self.file)
            && !file.starts_with(root)
        {
            return Some("file must be inside root");
        }
        if self.method.is_empty() || self.method.len() > 128 {
            return Some("method must be 1 to 128 characters");
        }

        None
    }
}

/// Whether the path belongs to the language server host.
#[must_use]
pub fn is_route(path: &str) -> bool {
    path.strip_prefix(PREFIX)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The call a request makes; none for a path under `/lsp` that names nothing.
#[must_use]
pub fn parse(method: &Method, path: &str) -> Option<Call> {
    match (method.as_str(), path.strip_prefix(PREFIX)?) {
        ("GET", "/status") => Some(Call::Status),
        ("POST", "/query") => Some(Call::Query),
        ("POST", "/diagnostics") => Some(Call::Diagnostics),
        _ => None,
    }
}

/// The initialization options a server entry is started with.
///
/// The configured value, each `{target-dir}` string replaced by the workspace's build folder. No
/// options means an empty object.
#[must_use]
pub fn init_options(entry: &ServerEntry, target_dir: &std::path::Path) -> Value {
    let mut options = entry.init_options.clone().unwrap_or_else(|| json!({}));
    fill_target_dir(&mut options, &target_dir.display().to_string());

    options
}

fn fill_target_dir(value: &mut Value, target_dir: &str) {
    match value {
        Value::String(text) if text == "{target-dir}" => target_dir.clone_into(text),
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| fill_target_dir(item, target_dir)),
        Value::Object(map) => map
            .values_mut()
            .for_each(|item| fill_target_dir(item, target_dir)),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

/// Most errors one diagnostics answer lists; `total` counts them all.
const MAX_ERRORS: usize = 50;

/// The LSP severity of an error.
const SEVERITY_ERROR: u64 = 1;

/// The HTTP status and body of a diagnostics answer: the file's errors (1-based lines), how many there are, and how old the
/// server's list is. Warnings, hints and information are left out.
#[must_use]
pub fn diagnostics_reply(answer: &Answer) -> (u16, Value) {
    let Answer::Value { value, .. } = answer else {
        return reply_of(answer, "textDocument/publishDiagnostics");
    };
    let errors: Vec<Value> = value
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|item| item.get("severity").and_then(Value::as_u64) == Some(SEVERITY_ERROR))
        .map(|item| {
            let line = item
                .pointer("/range/start/line")
                .and_then(Value::as_u64)
                .map_or(1, |zero_based| zero_based.saturating_add(1));

            json!({"line": line, "message": item.get("message").and_then(Value::as_str).unwrap_or("")})
        })
        .collect();
    let total = errors.len();
    let shown: Vec<Value> = errors.into_iter().take(MAX_ERRORS).collect();

    (
        200,
        json!({"state": "ready", "errors": shown, "total": total,
            "ageMs": value.get("ageMs").cloned().unwrap_or(Value::Null)}),
    )
}

/// Most locations one answer carries; the rest is a count and a `more` marker.
const MAX_LOCATIONS: usize = 100;

const REFERENCES_CAVEAT: &str =
    "server view. Before delete or signature change, confirm with text search";

/// The HTTP status and body of an answer to `method`. Every body carries `state`.
#[must_use]
pub fn reply_of(answer: &Answer, method: &str) -> (u16, Value) {
    match answer {
        Answer::Value { value, ready_after } => {
            let mut body = serde_json::Map::new();
            body.insert("state".into(), json!("ready"));
            body.insert("readyAfterMs".into(), json!(millis(*ready_after)));
            match value.as_array() {
                Some(items) if items.len() > MAX_LOCATIONS => {
                    let kept: Vec<&Value> = items.iter().take(MAX_LOCATIONS).collect();
                    body.insert("result".into(), json!(kept));
                    body.insert("total".into(), json!(items.len()));
                    body.insert("more".into(), json!(true));
                }
                _ => {
                    body.insert("result".into(), value.clone());
                }
            }
            if method == "textDocument/references" {
                body.insert("caveat".into(), json!(REFERENCES_CAVEAT));
            }
            (200, Value::Object(body))
        }
        Answer::NotReady { state, elapsed } => (
            200,
            json!({"state": "not-ready", "serverState": format!("{state:?}").to_lowercase(),
                "elapsedMs": millis(*elapsed)}),
        ),
        Answer::Unavailable(reason) => (503, json!({"state": "unavailable", "reason": reason})),
        Answer::Failed(error) => (502, json!({"state": "failed", "error": error})),
    }
}

fn millis(span: Duration) -> u64 {
    u64::try_from(span.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use ob_lsp::Readiness;
    use ob_lsp::config::LspSection;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::status("GET", "/lsp/status", Some(Call::Status))]
    #[case::query("POST", "/lsp/query", Some(Call::Query))]
    #[case::wrong_method("GET", "/lsp/query", None)]
    #[case::unknown("POST", "/lsp/dance", None)]
    fn routes(#[case] method: &str, #[case] path: &str, #[case] want: Option<Call>) {
        let item = Method::from_bytes(method.as_bytes()).unwrap();

        assert_eq!(parse(&item, path), want);
    }

    #[rstest]
    #[case("/lsp", true)]
    #[case("/lsp/status", true)]
    #[case("/lsps", false)]
    #[case("/session", false)]
    fn the_prefix_is_a_whole_segment(#[case] path: &str, #[case] want: bool) {
        assert_eq!(is_route(path), want);
    }

    #[rstest]
    #[case::fine(r#"{"lang":"rust","root":"/a","method":"workspace/symbol"}"#, None)]
    #[case::relative_root(
        r#"{"lang":"rust","root":"a","method":"m"}"#,
        Some("root must be an absolute path")
    )]
    #[case::relative_file(
        r#"{"lang":"rust","root":"/a","method":"m","file":"x.rs"}"#,
        Some("file must be an absolute path")
    )]
    #[case::nothing_to_go_on(
        r#"{"lang":"rust","method":"m"}"#,
        Some("name a file, or a root and a lang")
    )]
    #[case::root_without_lang(
        r#"{"root":"/a","method":"m"}"#,
        Some("name a file, or a root and a lang")
    )]
    #[case::file_only(r#"{"lang":"rust","method":"m","file":"/a/x.rs"}"#, None)]
    #[case::file_outside_root(
        r#"{"lang":"rust","root":"/a","method":"m","file":"/b/x.rs"}"#,
        Some("file must be inside root")
    )]
    #[case::empty_method(
        r#"{"lang":"rust","root":"/a","method":""}"#,
        Some("method must be 1 to 128 characters")
    )]
    fn bodies_are_checked(#[case] text: &str, #[case] want: Option<&str>) {
        let body: QueryBody = serde_json::from_str(text).unwrap();

        assert_eq!(body.problem(), want);
    }

    #[test]
    fn an_unknown_body_key_is_refused() {
        serde_json::from_str::<QueryBody>(r#"{"lang":"rust","root":"/a","method":"m","cmd":"x"}"#)
            .unwrap_err();
    }

    #[test]
    fn answers_carry_their_state() {
        let ready = Answer::Value {
            value: json!([1]),
            ready_after: Duration::from_millis(2400),
        };
        let loading = Answer::NotReady {
            state: Readiness::Indexing,
            elapsed: Duration::from_secs(3),
        };

        assert_eq!(
            reply_of(&ready, "textDocument/hover"),
            (
                200,
                json!({"state": "ready", "result": [1], "readyAfterMs": 2400})
            )
        );
        assert_eq!(
            reply_of(&loading, "textDocument/hover"),
            (
                200,
                json!({"state": "not-ready", "serverState": "indexing", "elapsedMs": 3000})
            )
        );
        assert_eq!(reply_of(&Answer::Unavailable("x".into()), "m").0, 503);
        assert_eq!(reply_of(&Answer::Failed("x".into()), "m").0, 502);
    }

    #[test]
    fn diagnostics_keep_only_errors_with_one_based_lines() {
        let answer = Answer::Value {
            value: json!({"ageMs": 40, "items": [
                {"severity": 1, "message": "mismatched types", "range": {"start": {"line": 6, "character": 0}}},
                {"severity": 2, "message": "unused", "range": {"start": {"line": 1, "character": 0}}},
            ]}),
            ready_after: Duration::ZERO,
        };

        assert_eq!(
            diagnostics_reply(&answer),
            (
                200,
                json!({"state": "ready", "total": 1, "ageMs": 40,
                    "errors": [{"line": 7, "message": "mismatched types"}]})
            )
        );
        assert_eq!(diagnostics_reply(&Answer::Failed("x".into())).0, 502);
    }

    #[test]
    fn a_long_list_is_capped_with_a_count_and_references_carry_a_caveat() {
        let many = Answer::Value {
            value: Value::Array((0..150).map(|index| json!(index)).collect()),
            ready_after: Duration::from_millis(5),
        };

        let (_, body) = reply_of(&many, "textDocument/references");

        assert_eq!(body["result"].as_array().map(Vec::len), Some(100));
        assert_eq!(body["total"], json!(150));
        assert_eq!(body["more"], json!(true));
        assert_eq!(body["caveat"], json!(REFERENCES_CAVEAT));
        assert_eq!(
            reply_of(&many, "textDocument/definition").1.get("caveat"),
            None
        );
    }

    fn entry(lang: &str) -> ServerEntry {
        LspSection::default()
            .with_provider_servers(crate::providers::PROVIDERS)
            .server(lang)
            .cloned()
            .unwrap_or_else(|| ServerEntry {
                lang: lang.into(),
                max_rss: None,
                init_options: None,
                command: "x".into(),
                args: Vec::new(),
                root_markers: Vec::new(),
                extensions: Vec::new(),
                outermost_root: false,
                ready_after_handshake: false,
                language_ids: std::collections::BTreeMap::new(),
            })
    }

    #[test]
    fn rust_analyzer_gets_its_own_target_and_no_check_on_save() {
        let options = init_options(&entry("rust"), std::path::Path::new("/t"));

        assert_eq!(options["checkOnSave"], json!(false));
        assert_eq!(options["cargo"]["targetDir"], json!("/t"));
    }

    #[test]
    fn a_server_without_options_gets_an_empty_object() {
        assert_eq!(
            init_options(&entry("other"), std::path::Path::new("/t")),
            json!({})
        );
    }

    #[test]
    fn the_typescript_server_never_starts_in_syntax_only_mode() {
        let options = init_options(&entry("typescript"), std::path::Path::new("/t"));

        assert_eq!(options, json!({"tsserver": {"useSyntaxServer": "never"}}));
    }
}
