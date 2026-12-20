//! The wire types, the refusal rules and the command line each action stands for.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{BODY_MAX, SCHEMA_VERSION};

/// What a frontend can ask the daemon to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Start,
    Rm,
    Icebox,
    Thaw,
    Send,
    /// Run a pending request the user was shown (a human decision).
    RequestApprove,
    /// Deny a pending request the user was shown (a human decision).
    RequestDeny,
    /// Write the root config change a person was shown (a human decision).
    ProposalApply,
    /// Reject the root config change a person was shown (a human decision).
    ProposalReject,
}

impl Action {
    /// The action named `name`.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        [
            Self::Start,
            Self::Rm,
            Self::Icebox,
            Self::Thaw,
            Self::Send,
            Self::RequestApprove,
            Self::RequestDeny,
            Self::ProposalApply,
            Self::ProposalReject,
        ]
        .into_iter()
        .find(|action| action.name() == name)
    }

    /// The name on the wire, which is also the command it runs.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Rm => "rm",
            Self::Icebox => "icebox",
            Self::Thaw => "thaw",
            Self::Send => "send",
            Self::RequestApprove => "request-approve",
            Self::RequestDeny => "request-deny",
            Self::ProposalApply => "proposal-apply",
            Self::ProposalReject => "proposal-reject",
        }
    }

    /// Whether only a person may ask for it: the request must carry the human token, which no agent holds.
    #[must_use]
    pub const fn needs_human(self) -> bool {
        matches!(
            self,
            Self::RequestApprove | Self::RequestDeny | Self::ProposalApply | Self::ProposalReject
        )
    }
}

/// One action request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub version: u32,
    pub action: String,
    #[serde(default)]
    pub args: Map<String, Value>,
    pub idempotency_key: String,
    pub client_id: String,
    /// The secret a person's frontend reads from the daemon's folder; the daemon checks it for [`Action::needs_human`] actions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub human_token: Option<String>,
}

/// Where an action stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ok,
    Failed,
    /// Another request of the same key is still running.
    Running,
}

/// The answer to an action: the id of the run, how it ended and what the command said.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Response {
    pub id: String,
    pub status: Status,
    #[serde(default)]
    pub output: String,
    #[serde(default)]
    pub error: String,
}

/// Why a request is refused, with the HTTP status the daemon answers it with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub status: u16,
    pub error: String,
}

fn refused(status: u16, error: impl Into<String>) -> Refusal {
    Refusal {
        status,
        error: error.into(),
    }
}

/// A word that is safe as one command-line argument: not empty, no leading dash, no whitespace or control characters.
fn is_word(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with('-')
        && text.len() <= 256
        && !text
            .chars()
            .any(|item| item.is_whitespace() || item.is_control())
}

fn word<'a>(args: &'a Map<String, Value>, key: &str) -> Result<&'a str, Refusal> {
    match args.get(key).and_then(Value::as_str) {
        Some(text) if is_word(text) => Ok(text),
        _ => Err(refused(400, format!("args.{key} must be a plain word"))),
    }
}

fn flag(args: &Map<String, Value>, key: &str) -> Result<bool, Refusal> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(refused(400, format!("args.{key} must be a boolean"))),
    }
}

fn text<'a>(args: &'a Map<String, Value>, key: &str) -> Result<&'a str, Refusal> {
    match args.get(key).and_then(Value::as_str) {
        Some(value)
            if !value.is_empty() && !value.starts_with('-') && value.len() <= BODY_MAX / 2 =>
        {
            Ok(value)
        }
        _ => Err(refused(
            400,
            format!("args.{key} must be non-empty text that does not start with a dash"),
        )),
    }
}

/// The known keys of `args`; any other key is refused so a typo never runs a different command.
fn only(args: &Map<String, Value>, known: &[&str]) -> Result<(), Refusal> {
    args.keys()
        .find(|key| !known.contains(&key.as_str()))
        .map_or(Ok(()), |key| {
            Err(refused(400, format!("unknown argument {key}")))
        })
}

/// The checks every request passes before it runs: the schema version, the action name, and who is asking.
///
/// # Errors
/// A 409 for another schema version, a 400 for an empty key or client, an unknown action or bad arguments.
pub fn refuse(request: &Request) -> Result<Action, Refusal> {
    if request.version != SCHEMA_VERSION {
        return Err(refused(
            409,
            format!(
                "action schema version mismatch: server {SCHEMA_VERSION}, client {}",
                request.version
            ),
        ));
    }
    if !is_word(&request.idempotency_key) || !is_word(&request.client_id) {
        return Err(refused(
            400,
            "idempotencyKey and clientId must be plain words",
        ));
    }
    let action = Action::parse(&request.action)
        .ok_or_else(|| refused(400, format!("unknown action {}", request.action)))?;
    argv(action, &request.args)?;
    if action.needs_human() && request.human_token.as_deref().is_none_or(str::is_empty) {
        return Err(refused(
            403,
            format!("{} needs the human token", action.name()),
        ));
    }
    Ok(action)
}

/// The command line an action stands for, from the words of the command on.
///
/// # Errors
/// A 400 naming the argument that is missing, mistyped or unknown.
pub fn argv(action: Action, args: &Map<String, Value>) -> Result<Vec<String>, Refusal> {
    let mut line = match action {
        Action::RequestApprove => vec!["request".to_owned(), "approve-shown".to_owned()],
        Action::RequestDeny => vec!["request".to_owned(), "deny-shown".to_owned()],
        Action::ProposalApply => vec!["guard".to_owned(), "apply-shown".to_owned()],
        Action::ProposalReject => vec!["guard".to_owned(), "reject-shown".to_owned()],
        Action::Start | Action::Rm | Action::Icebox | Action::Thaw | Action::Send => {
            vec![action.name().to_owned()]
        }
    };
    match action {
        Action::RequestApprove => {
            only(args, &["id", "digest", "workspace"])?;
            line.push(word(args, "id")?.to_owned());
            line.push(word(args, "digest")?.to_owned());
            if flag(args, "workspace")? {
                line.push("--workspace".to_owned());
            }
        }
        Action::RequestDeny | Action::ProposalApply | Action::ProposalReject => {
            only(args, &["id", "digest"])?;
            line.push(word(args, "id")?.to_owned());
            line.push(word(args, "digest")?.to_owned());
        }
        Action::Icebox => {
            only(args, &["workspace", "prune", "dropWorktree"])?;
            line.push(word(args, "workspace")?.to_owned());
            if flag(args, "prune")? {
                line.push("--prune".to_owned());
            }
            if flag(args, "dropWorktree")? {
                line.push("--drop-worktree".to_owned());
            }
        }
        Action::Thaw => {
            only(args, &["workspace", "prompt"])?;
            line.push(word(args, "workspace")?.to_owned());
            if args.contains_key("prompt") {
                line.extend(["--prompt".to_owned(), text(args, "prompt")?.to_owned()]);
            }
        }
        Action::Rm => {
            only(args, &["workspace", "force"])?;
            line.push(word(args, "workspace")?.to_owned());
            if flag(args, "force")? {
                line.push("--force".to_owned());
            }
        }
        Action::Send => {
            only(args, &["workspace", "text"])?;
            line.push(word(args, "workspace")?.to_owned());
            line.push(text(args, "text")?.to_owned());
        }
        Action::Start => {
            only(args, &["repo", "id", "prompt"])?;
            line.push(word(args, "repo")?.to_owned());
            line.push(word(args, "id")?.to_owned());
            if args.contains_key("prompt") {
                line.extend(["--prompt".to_owned(), text(args, "prompt")?.to_owned()]);
            }
        }
    }
    Ok(line)
}

/// The action a command line stands for, when it is exactly one the daemon can run: the inverse of [`argv`].
///
/// Anything else (another flag, a missing word, a command that is not an action) is `None`, so the caller runs it itself and
/// reports its own usage error.
#[must_use]
pub fn from_words(words: &[String]) -> Option<(Action, Map<String, Value>)> {
    let (name, rest) = words.split_first()?;
    let action = Action::parse(name).filter(|found| !found.needs_human())?;
    let (mut args, mut tail) = (Map::new(), rest.iter());
    let first = tail.next()?;
    let lead = if action == Action::Start {
        "repo"
    } else {
        "workspace"
    };
    args.insert(lead.to_owned(), Value::String(first.clone()));
    let rest: Vec<&str> = tail.map(String::as_str).collect();
    match (action, rest.as_slice()) {
        (Action::Send, [text]) => {
            args.insert("text".to_owned(), Value::String((*text).to_owned()));
        }
        (Action::Start, [id, flags @ ..]) => {
            args.insert("id".to_owned(), Value::String((*id).to_owned()));
            prompt_flag(&mut args, flags)?;
        }
        (Action::Thaw, flags) => prompt_flag(&mut args, flags)?,
        (Action::Rm, []) => {}
        (Action::Rm, ["--force"]) => {
            args.insert("force".to_owned(), Value::Bool(true));
        }
        (Action::Icebox, flags) => {
            for flag in flags {
                let key = match *flag {
                    "--prune" => "prune",
                    "--drop-worktree" => "dropWorktree",
                    _ => return None,
                };
                args.insert(key.to_owned(), Value::Bool(true));
            }
        }
        _ => return None,
    }
    argv(action, &args).ok()?;
    Some((action, args))
}

/// `[]` or `["--prompt", text]` into `args.prompt`; any other flags are `None`.
fn prompt_flag(args: &mut Map<String, Value>, flags: &[&str]) -> Option<()> {
    match flags {
        [] => Some(()),
        ["--prompt", text] => {
            args.insert("prompt".to_owned(), Value::String((*text).to_owned()));
            Some(())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    fn request(action: &str, args: &Value) -> Request {
        Request {
            version: SCHEMA_VERSION,
            action: action.to_owned(),
            args: args.as_object().cloned().unwrap_or_default(),
            idempotency_key: "key-1".to_owned(),
            client_id: "gui-1".to_owned(),
            human_token: None,
        }
    }

    #[rstest]
    #[case("icebox", json!({"workspace": "w1"}), &["icebox", "w1"])]
    #[case("icebox", json!({"workspace": "w1", "prune": true, "dropWorktree": true}), &["icebox", "w1", "--prune", "--drop-worktree"])]
    #[case("thaw", json!({"workspace": "w1", "prompt": "go on"}), &["thaw", "w1", "--prompt", "go on"])]
    #[case("rm", json!({"workspace": "w1", "force": true}), &["rm", "w1", "--force"])]
    #[case("send", json!({"workspace": "w1", "text": "hello there"}), &["send", "w1", "hello there"])]
    #[case("start", json!({"repo": "app", "id": "ENG-1"}), &["start", "app", "ENG-1"])]
    #[case("request-approve", json!({"id": "ab12", "digest": "d1", "workspace": true}), &["request", "approve-shown", "ab12", "d1", "--workspace"])]
    #[case("request-deny", json!({"id": "ab12", "digest": "d1"}), &["request", "deny-shown", "ab12", "d1"])]
    #[case("proposal-apply", json!({"id": "p1", "digest": "d1"}), &["guard", "apply-shown", "p1", "d1"])]
    #[case("proposal-reject", json!({"id": "p1", "digest": "d1"}), &["guard", "reject-shown", "p1", "d1"])]
    fn an_action_is_one_command_line(
        #[case] name: &str,
        #[case] args: Value,
        #[case] want: &[&str],
    ) {
        let mut asked = request(name, &args);
        asked.human_token = Some("secret".to_owned());
        let action = refuse(&asked).unwrap();
        assert_eq!(argv(action, args.as_object().unwrap()).unwrap(), want);
    }

    #[rstest]
    #[case("icebox", json!({"workspace": "--force"}), 400)]
    #[case("icebox", json!({"workspace": "a b"}), 400)]
    #[case("icebox", json!({}), 400)]
    #[case("icebox", json!({"workspace": "w1", "prune": "yes"}), 400)]
    #[case("icebox", json!({"workspace": "w1", "frce": true}), 400)]
    #[case("send", json!({"workspace": "w1", "text": ""}), 400)]
    #[case("send", json!({"workspace": "w1", "text": "--force"}), 400)]
    #[case("approve", json!({}), 400)]
    fn bad_requests_are_refused(#[case] name: &str, #[case] args: Value, #[case] status: u16) {
        assert_eq!(refuse(&request(name, &args)).unwrap_err().status, status);
    }

    #[rstest]
    #[case(&["icebox", "w1"], true)]
    #[case(&["icebox", "w1", "--prune", "--drop-worktree"], true)]
    #[case(&["thaw", "w1", "--prompt", "go on"], true)]
    #[case(&["rm", "w1", "--force"], true)]
    #[case(&["send", "w1", "hello there"], true)]
    #[case(&["start", "app", "ENG-1", "--prompt", "x"], true)]
    #[case(&["start", "app", "--task", "slug"], false)]
    #[case(&["icebox", "w1", "--bogus"], false)]
    #[case(&["icebox"], false)]
    #[case(&["rm", "--force"], false)]
    #[case(&["send", "w1"], false)]
    #[case(&["status"], false)]
    fn a_command_line_round_trips_to_the_same_words(
        #[case] words: &[&str],
        #[case] forwards: bool,
    ) {
        let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
        let Some((action, args)) = from_words(&words) else {
            assert!(!forwards, "{words:?} should forward");
            return;
        };
        assert!(forwards, "{words:?} should not forward");
        let mut again = argv(action, &args).unwrap();
        // flag order is the wire order, so compare as sets of words
        again.sort();
        let mut want = words;
        want.sort();
        assert_eq!(again, want);
    }

    #[test]
    fn another_schema_version_is_a_409_naming_both() {
        let mut item = request("thaw", &json!({"workspace": "w1"}));
        item.version = 2;
        assert_eq!(
            refuse(&item).unwrap_err(),
            Refusal {
                status: 409,
                error: "action schema version mismatch: server 1, client 2".to_owned()
            }
        );
    }

    #[rstest]
    #[case(None, 403)]
    #[case(Some(""), 403)]
    #[case(Some("secret"), 0)]
    fn a_human_action_needs_the_token(#[case] token: Option<&str>, #[case] status: u16) {
        let mut item = request("request-deny", &json!({"id": "ab12", "digest": "d1"}));
        item.human_token = token.map(str::to_owned);
        assert_eq!(
            refuse(&item).map_or_else(|refusal| refusal.status, |_| 0),
            status
        );
    }

    #[test]
    fn a_human_action_is_never_forwarded_from_words() {
        let words = ["request-deny", "ab12", "d1"].map(str::to_owned);
        assert_eq!(from_words(&words), None);
    }

    #[test]
    fn a_request_needs_a_key_and_a_client() {
        let mut item = request("thaw", &json!({"workspace": "w1"}));
        item.client_id = String::new();
        assert_eq!(refuse(&item).unwrap_err().status, 400);
    }
}
