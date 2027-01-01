//! The real Jira calls. The token goes only to the server of jira-cli's own config, never to a URL a repo file names.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use super::jira_sync::{Edges, Graph, JiraApi, Method, Routes};

const TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy)]
enum Auth {
    Basic,
    Bearer,
}

#[expect(
    missing_debug_implementations,
    reason = "holds the API token, which must not be printable"
)]
pub struct Rest {
    server: String,
    login: String,
    token: String,
    auth: Auth,
    board: Option<u64>,
}

fn config_path(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let set = |key: &str| env(key).filter(|value| !value.is_empty());

    set("JIRA_CONFIG_FILE").map(PathBuf::from).or_else(|| {
        set("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| set("HOME").map(|home| Path::new(&home).join(".config")))
            .map(|config| config.join(".jira/.config.yml"))
    })
}

fn loopback_http(server: &str) -> bool {
    reqwest::Url::parse(server).is_ok_and(|url| {
        url.scheme() == "http"
            && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
    })
}

/// Why a reply failed, from Jira's error body.
fn said(status: u16, body: &str) -> String {
    let parsed: Value = serde_json::from_str(body).unwrap_or_default();
    let messages = parsed.get("errorMessages").and_then(Value::as_array);
    let fields = parsed.get("errors").and_then(Value::as_object);
    let why: Vec<&str> = messages
        .into_iter()
        .flatten()
        .chain(fields.into_iter().flatten().map(|(_, why)| why))
        .filter_map(Value::as_str)
        .collect();

    format!("jira: HTTP {status} {}", why.join("; "))
        .trim_end()
        .to_owned()
}

impl Rest {
    /// The account of jira-cli's config and `JIRA_API_TOKEN`; the error says what is missing.
    ///
    /// # Errors
    /// The token, the config or the account is missing.
    pub fn load(env: &dyn Fn(&str) -> Option<String>) -> Result<Self, String> {
        let token = env("JIRA_API_TOKEN")
            .filter(|token| !token.is_empty())
            .ok_or("jira: set JIRA_API_TOKEN; a token kept in the keychain or netrc is not read")?;
        let path = config_path(env).ok_or("jira: no home folder for the jira-cli config")?;
        let file = path.display().to_string();
        let text = std::fs::read_to_string(&path)
            .map_err(|why| format!("jira: cannot read {file}: {why}; run jira init"))?;
        let account = ob_config::jira_account(&text, &file)
            .map_err(|why| format!("jira: {why}"))?
            .ok_or_else(|| format!("jira: {file} names no server"))?;

        if !account.server.starts_with("https://") && !loopback_http(&account.server) {
            return Err(format!("jira: the server in {file} is not https"));
        }
        let kind = env("JIRA_AUTH_TYPE").or(account.auth_type);
        let auth = match kind.as_deref() {
            None | Some("" | "basic") => Auth::Basic,
            Some("bearer") => Auth::Bearer,
            Some(other) => return Err(format!("jira: auth type {other} is not supported")),
        };

        Ok(Self {
            server: account.server,
            login: account.login,
            token,
            auth,
            board: account.board,
        })
    }

    pub(crate) fn server(&self) -> &str {
        &self.server
    }

    /// The board jira-cli is set up with.
    #[must_use]
    pub const fn board(&self) -> Option<u64> {
        self.board
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<(u16, String), reqwest::Error> {
        let builder = reqwest::Client::builder().timeout(TIMEOUT);
        // a proxy would carry a loopback server's token off this machine in the clear
        let builder = if loopback_http(&self.server) {
            builder.no_proxy()
        } else {
            builder
        };
        let client = builder.build()?;
        let url = format!("{}{path}", self.server);
        let request = match method {
            Method::Get => client.get(url),
            Method::Put => client.put(url),
            Method::Post => client.post(url),
        };
        let request = match self.auth {
            Auth::Basic => request.basic_auth(&self.login, Some(&self.token)),
            Auth::Bearer => request.bearer_auth(&self.token),
        };
        let request = match body {
            Some(body) => request.json(body),
            None => request,
        };
        let reply = request.send().await?;
        let status = reply.status().as_u16();

        Ok((status, reply.text().await?))
    }
}

impl JiraApi for Rest {
    fn call(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value, String> {
        let failed = |why: String| format!("jira: the request failed: {why}");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|why| failed(why.to_string()))?;
        let (status, text) = runtime
            .block_on(self.send(method, path, body))
            .map_err(|why| {
                let why = why.without_url();
                let first: &dyn std::error::Error = &why;
                let causes: Vec<String> =
                    std::iter::successors(Some(first), |cause| cause.source())
                        .map(ToString::to_string)
                        .collect();

                failed(causes.join(": "))
            })?;

        if !(200..300).contains(&status) {
            return Err(said(status, &text));
        }

        // a write answers with no body
        Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
    }
}

/// The learned maps of one server, in `<meta>/jira-transitions.json`. Only obd's tracker pass writes it.
pub(crate) struct RouteFile {
    pub(crate) path: PathBuf,
    pub(crate) server: String,
    /// Why the last save failed, for the caller to log.
    pub(crate) failed: RefCell<Option<String>>,
}

impl Routes for RouteFile {
    fn learn(&self, scope: &str, from: &str, edges: Edges) -> Graph {
        let mut all: std::collections::BTreeMap<String, Graph> =
            std::fs::read_to_string(&self.path)
                .ok()
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_default();
        let graph = all.entry(format!("{} {scope}", self.server)).or_default();

        let changed = graph.get(from) != Some(&edges);
        graph.insert(from.to_owned(), edges);
        let learned = graph.clone();

        if changed && let Err(why) = ob_fs::write_json(&self.path, &all) {
            self.failed.replace(Some(why.to_string()));
        }

        learned
    }
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::ip("http://127.0.0.1:8080", true)]
    #[case::name("http://localhost/jira", true)]
    #[case::v6("http://[::1]:8080", true)]
    #[case::remote("http://acme.example", false)]
    #[case::userinfo("http://localhost:80@acme.example", false)]
    #[case::suffix("http://localhost.acme.example", false)]
    fn plain_http_only_stays_on_this_machine(#[case] server: &str, #[case] allowed: bool) {
        assert_eq!(loopback_http(server), allowed);
    }
}
