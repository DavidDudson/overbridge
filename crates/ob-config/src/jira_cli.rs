//! The account jira-cli is set up with: the only server the Jira API token is ever sent to.

use crate::{ConfigError, parse_yaml};

/// The server, login and auth type of a jira-cli config file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JiraAccount {
    pub server: String,
    pub login: String,
    pub auth_type: Option<String>,
    /// The board `jira init` picked.
    pub board: Option<u64>,
}

/// The account in `text`, the jira-cli config read from `file`; none when it names no server.
///
/// # Errors
/// The YAML error, or a [`ConfigError::Defer`].
pub fn jira_account(text: &str, file: &str) -> Result<Option<JiraAccount>, ConfigError> {
    let parsed = parse_yaml(text, file)?;
    let read = |key: &str| {
        parsed
            .get(key)
            .and_then(crate::Json::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };

    Ok(read("server").map(|server| JiraAccount {
        server: server.trim_end_matches('/').to_owned(),
        login: read("login").unwrap_or_default(),
        auth_type: read("auth_type"),
        board: parsed
            .get("board")
            .and_then(|board| board.get("id"))
            .and_then(crate::Json::as_u64),
    }))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn reads_the_server_login_and_auth_type() {
        let text = "server: https://acme.example/\nlogin: me@acme.example\nauth_type: bearer\nboard:\n  id: 7\n";

        assert_eq!(
            jira_account(text, "c.yml").unwrap(),
            Some(JiraAccount {
                server: "https://acme.example".to_owned(),
                login: "me@acme.example".to_owned(),
                auth_type: Some("bearer".to_owned()),
                board: Some(7),
            })
        );
        assert_eq!(jira_account("login: me\n", "c.yml").unwrap(), None);
    }
}
