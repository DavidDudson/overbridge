//! Routes one debugging pipe between several clients, each in a browser session of its own.
//!
//! The browser keeps them apart: every client gets one from `Target.attachToBrowserTarget`, so its replies, events and pages carry
//! a session id no other client owns. A client never sees that id and cannot name another's.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::hold::{Verdict, judge, refusal};
use crate::steps::{StepLog, step_of};

pub(crate) type ClientId = u64;

/// Requests that act on the page or read it for the agent. Housekeeping a `DevTools` client sends by itself is left out.
const ACTIONS: [&str; 8] = [
    "Page.navigate",
    "Page.reload",
    "Page.navigateToHistoryEntry",
    "Page.captureScreenshot",
    "Runtime.evaluate",
    "Runtime.callFunctionOn",
    "Accessibility.getFullAXTree",
    "Target.createTarget",
];

/// What the holder must do with a message.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Out {
    Browser(Vec<u8>),
    Client(ClientId, Vec<u8>),
    Acted(Action),
    /// The user stopped the agents or handed the browser back.
    Stopped(bool),
}

/// An agent acted.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Action {
    /// The page it was in, when it was inside one.
    pub(crate) target: Option<String>,
    /// The step the request makes, when it makes one.
    pub(crate) what: Option<String>,
}

/// What an agent's request gets while the user has the browser.
const STOPPED: &str =
    "the user stopped you and took the browser back; wait until they hand it to you again";

#[derive(Debug, Default)]
struct Client {
    user: bool,
    session: Option<String>,
    /// Requests that arrived before the browser session did.
    queued: Vec<Value>,
}

#[derive(Debug, Default)]
pub(crate) struct Mux {
    pid: u32,
    clients: BTreeMap<ClientId, Client>,
    owners: BTreeMap<String, ClientId>,
    targets: BTreeMap<String, String>,
    /// The holder's own request ids, waiting for a client's browser session.
    attaching: BTreeMap<u64, ClientId>,
    next_id: u64,
    driving: Driving,
    stopped: bool,
    log: StepLog,
}

fn wire(message: &Value) -> Vec<u8> {
    let mut bytes = message.to_string().into_bytes();

    bytes.push(0);

    bytes
}

fn text<'a>(value: &'a Value, pointer: &str) -> Option<&'a str> {
    value.pointer(pointer).and_then(Value::as_str)
}

fn acts(method: &str) -> bool {
    method.starts_with("Input.") || ACTIONS.contains(&method)
}

/// Whether an agent is acting, and on which page when that is known.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum Driving {
    #[default]
    Idle,
    On(Option<String>),
}

impl Mux {
    pub(crate) fn of(pid: u32) -> Self {
        Self {
            pid,
            ..Self::default()
        }
    }

    pub(crate) fn agent_attached(&self) -> bool {
        self.clients.values().any(|client| !client.user)
    }

    pub(crate) fn join(&mut self, id: ClientId) -> Out {
        self.next_id = self.next_id.saturating_add(1);
        self.attaching.insert(self.next_id, id);
        self.clients.insert(id, Client::default());

        Out::Browser(wire(
            &json!({"id": self.next_id, "method": "Target.attachToBrowserTarget"}),
        ))
    }

    /// Ends the client's browser session, which ends the page sessions under it.
    pub(crate) fn leave(&mut self, id: ClientId) -> Option<Out> {
        self.owners.retain(|_, owner| *owner != id);
        self.targets
            .retain(|session, _| self.owners.contains_key(session));

        let session = self.clients.remove(&id)?.session?;

        Some(self.detach(&session))
    }

    fn detach(&mut self, session: &str) -> Out {
        self.next_id = self.next_id.saturating_add(1);

        Out::Browser(wire(&json!({
            "id": self.next_id,
            "method": "Target.detachFromTarget",
            "params": {"sessionId": session},
        })))
    }

    /// An agent acted at `at_ms`; an action that was on its way when the user stopped them counts for nothing.
    pub(crate) fn acted(&mut self, action: Action, at_ms: u64) -> Vec<Out> {
        if self.stopped {
            return Vec::new();
        }

        // a new run lists its own steps
        if self.driving == Driving::Idle {
            self.log = StepLog::default();
        }

        let driving = Driving::On(action.target);
        let moved = driving != self.driving;
        let listed = action.what.is_some_and(|what| self.log.record(what, at_ms));

        self.driving = driving;

        if moved || listed {
            self.tell_users()
        } else {
            Vec::new()
        }
    }

    /// The agent has been quiet long enough to count as done.
    pub(crate) fn quiet(&mut self) -> Vec<Out> {
        if self.driving == Driving::Idle {
            return Vec::new();
        }

        self.driving = Driving::Idle;
        self.tell_users()
    }

    /// Stops every agent, or hands the browser back to them.
    pub(crate) fn set_stopped(&mut self, stopped: bool) -> Vec<Out> {
        self.stopped = stopped;

        if stopped {
            self.driving = Driving::Idle;
        }

        self.tell_users()
    }

    fn state(&self) -> Value {
        json!({
            "driving": self.driving != Driving::Idle,
            "stopped": self.stopped,
            "targetId": self.target(),
            "steps": self.log.rows(),
            "count": self.log.count(),
        })
    }

    fn tell_users(&self) -> Vec<Out> {
        let event = wire(&json!({"method": "Overbridge.driving", "params": self.state()}));

        self.clients
            .iter()
            .filter(|(_, client)| client.user)
            .map(|(id, _)| Out::Client(*id, event.clone()))
            .collect()
    }

    fn target(&self) -> Option<String> {
        match &self.driving {
            Driving::On(target) => target.clone(),
            Driving::Idle => None,
        }
    }

    pub(crate) fn client_sent(&mut self, id: ClientId, frame: &[u8]) -> Vec<Out> {
        let request = serde_json::from_slice::<Value>(frame).ok();

        match request
            .as_ref()
            .and_then(|request| text(request, "/method"))
        {
            Some("Overbridge.hello") => {
                return request
                    .as_ref()
                    .map_or_else(Vec::new, |request| self.hello(id, request));
            }
            Some(method @ ("Overbridge.stop" | "Overbridge.resume")) if self.is_user(id) => {
                let stopped = method == "Overbridge.stop";

                return std::iter::once(Out::Stopped(stopped))
                    .chain(self.set_stopped(stopped))
                    .collect();
            }
            _ => {}
        }

        match (judge(frame), request) {
            (Verdict::Answer(answer), _) => vec![Out::Client(id, answer)],
            (Verdict::Pass, Some(request)) => self.send(id, request),
            _ => Vec::new(),
        }
    }

    fn hello(&mut self, id: ClientId, request: &Value) -> Vec<Out> {
        let Some(client) = self.clients.get_mut(&id) else {
            return Vec::new();
        };

        client.user = text(request, "/params/role") == Some("user");

        let mut params = json!({"pid": self.pid});

        if let (Some(params), Value::Object(state)) = (params.as_object_mut(), self.state()) {
            params.extend(state);
        }

        vec![Out::Client(
            id,
            wire(&json!({"method": "Overbridge.hello", "params": params})),
        )]
    }

    fn is_user(&self, id: ClientId) -> bool {
        self.clients.get(&id).is_some_and(|client| client.user)
    }

    fn owns(&self, id: ClientId, session: &str) -> bool {
        self.owners.get(session) == Some(&id)
    }

    fn send(&mut self, id: ClientId, mut request: Value) -> Vec<Out> {
        let stopped = self.stopped;
        let Some(client) = self.clients.get_mut(&id) else {
            return Vec::new();
        };

        // a new target waits for this before it runs, so refusing it would freeze the user's popup
        let release = request.get("method").and_then(Value::as_str)
            == Some("Runtime.runIfWaitingForDebugger");

        if stopped && !client.user && !release {
            return vec![Out::Client(id, refusal(&request, STOPPED))];
        }

        let Some(own) = client.session.clone() else {
            client.queued.push(request);

            return Vec::new();
        };
        let envelope_session = text(&request, "/sessionId").map(str::to_owned);
        let method = text(&request, "/method").unwrap_or_default().to_owned();
        let param_session =
            text(&request, "/params/sessionId").filter(|_| method.starts_with("Target."));

        if [envelope_session.as_deref(), param_session]
            .into_iter()
            .flatten()
            .any(|session| !self.owns(id, session))
        {
            return vec![Out::Client(
                id,
                refusal(&request, "this session belongs to another client"),
            )];
        }

        let acted = (acts(&method) && !self.is_user(id)).then(|| {
            Out::Acted(Action {
                target: envelope_session
                    .as_ref()
                    .and_then(|session| self.targets.get(session))
                    .cloned(),
                what: step_of(&method, request.get("params")),
            })
        });

        if envelope_session.is_none()
            && let Some(map) = request.as_object_mut()
        {
            map.insert("sessionId".to_owned(), Value::String(own));
        }

        acted
            .into_iter()
            .chain([Out::Browser(wire(&request))])
            .collect()
    }

    pub(crate) fn browser_sent(&mut self, frame: &[u8]) -> Vec<Out> {
        let Ok(mut message) = serde_json::from_slice::<Value>(frame) else {
            return Vec::new();
        };
        let Some(session) = text(&message, "/sessionId").map(str::to_owned) else {
            return self.attached_client(&message);
        };
        let Some(owner) = self.owners.get(&session).copied() else {
            return Vec::new();
        };

        self.follow(owner, &message);

        let root = self
            .clients
            .get(&owner)
            .is_some_and(|client| client.session.as_ref() == Some(&session));
        let bytes = match message.as_object_mut() {
            Some(map) if root => {
                map.shift_remove("sessionId");

                wire(&message)
            }
            _ => [frame, &[0]].concat(),
        };

        vec![Out::Client(owner, bytes)]
    }

    /// Keeps track of the page sessions a client opens.
    fn follow(&mut self, owner: ClientId, message: &Value) {
        if let Some(child) = text(message, "/result/sessionId") {
            self.owners.insert(child.to_owned(), owner);
        }

        match (text(message, "/method"), text(message, "/params/sessionId")) {
            (Some("Target.attachedToTarget"), Some(child)) => {
                self.owners.insert(child.to_owned(), owner);

                if let Some(target) = text(message, "/params/targetInfo/targetId") {
                    self.targets.insert(child.to_owned(), target.to_owned());
                }
            }
            (Some("Target.detachedFromTarget"), Some(child)) => {
                self.owners.remove(child);
                self.targets.remove(child);
            }
            _ => {}
        }
    }

    /// The answer to the holder's own attach: the client's queued requests go out.
    fn attached_client(&mut self, message: &Value) -> Vec<Out> {
        let asked = message
            .get("id")
            .and_then(Value::as_u64)
            .and_then(|id| self.attaching.remove(&id));
        let (Some(id), Some(session)) = (asked, text(message, "/result/sessionId")) else {
            return Vec::new();
        };
        let Some(client) = self.clients.get_mut(&id) else {
            return vec![self.detach(session)];
        };

        client.session = Some(session.to_owned());

        let queued = std::mem::take(&mut client.queued);

        self.owners.insert(session.to_owned(), id);

        queued
            .into_iter()
            .flat_map(|request| self.send(id, request))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    const AGENT: ClientId = 1;
    const USER: ClientId = 2;

    /// An agent in browser session `A` with page `PA`, and the user in `B` with page `PB`, both on target `T`.
    fn two_clients() -> Mux {
        let mut mux = Mux::of(7);

        for (id, attach, root, page) in [(AGENT, 1, "A", "PA"), (USER, 2, "B", "PB")] {
            mux.join(id);
            mux.browser_sent(
                format!(r#"{{"id":{attach},"result":{{"sessionId":"{root}"}}}}"#).as_bytes(),
            );
            mux.browser_sent(
                format!(r#"{{"method":"Target.attachedToTarget","params":{{"sessionId":"{page}","targetInfo":{{"targetId":"T"}}}},"sessionId":"{root}"}}"#).as_bytes(),
            );
        }

        mux.client_sent(
            USER,
            br#"{"method":"Overbridge.hello","params":{"role":"user"}}"#,
        );

        mux
    }

    fn lines(out: Vec<Out>) -> Vec<String> {
        let text = |bytes: Vec<u8>| {
            String::from_utf8_lossy(&bytes)
                .trim_end_matches('\0')
                .to_owned()
        };

        out.into_iter()
            .map(|out| match out {
                Out::Browser(bytes) => format!("browser {}", text(bytes)),
                Out::Client(id, bytes) => format!("{id} {}", text(bytes)),
                Out::Acted(action) => format!("acted {}", action.target.unwrap_or_default()),
                Out::Stopped(stopped) => format!("stopped {stopped}"),
            })
            .collect()
    }

    #[rstest]
    #[case::a_reply_to_the_browser_session_loses_the_session(
        r#"{"id":5,"result":{},"sessionId":"A"}"#, &[r#"1 {"id":5,"result":{}}"#])]
    #[case::the_same_id_for_the_other_client(
        r#"{"id":5,"result":{},"sessionId":"B"}"#, &[r#"2 {"id":5,"result":{}}"#])]
    #[case::a_page_event_keeps_its_session(
        r#"{"method":"Page.loadEventFired","sessionId":"PB"}"#, &[r#"2 {"method":"Page.loadEventFired","sessionId":"PB"}"#])]
    #[case::an_unknown_session_reaches_nobody(r#"{"method":"Page.loadEventFired","sessionId":"X"}"#, &[])]
    #[case::the_holders_own_traffic_reaches_nobody(r#"{"id":9,"result":{}}"#, &[])]
    fn what_the_browser_sends_reaches_only_its_owner(#[case] message: &str, #[case] want: &[&str]) {
        assert_eq!(lines(two_clients().browser_sent(message.as_bytes())), want);
    }

    #[rstest]
    #[case::a_browser_request_goes_into_the_clients_session(
        USER, r#"{"id":1,"method":"Browser.getVersion"}"#,
        &[r#"browser {"id":1,"method":"Browser.getVersion","sessionId":"B"}"#])]
    #[case::an_agent_action_is_noted_with_its_target(
        AGENT, r#"{"id":2,"method":"Input.insertText","sessionId":"PA"}"#,
        &["acted T", r#"browser {"id":2,"method":"Input.insertText","sessionId":"PA"}"#])]
    #[case::the_users_input_is_not(
        USER, r#"{"id":2,"method":"Input.insertText","sessionId":"PB"}"#,
        &[r#"browser {"id":2,"method":"Input.insertText","sessionId":"PB"}"#])]
    #[case::another_clients_page(
        AGENT, r#"{"id":3,"method":"Page.enable","sessionId":"PB"}"#,
        &[r#"1 {"id":3,"error":{"code":-32000,"message":"this session belongs to another client"},"sessionId":"PB"}"#])]
    #[case::another_clients_session_as_a_parameter(
        AGENT, r#"{"id":4,"method":"Target.detachFromTarget","params":{"sessionId":"B"}}"#,
        &[r#"1 {"id":4,"error":{"code":-32000,"message":"this session belongs to another client"}}"#])]
    #[case::a_refused_method_is_answered_in_its_session(
        AGENT, r#"{"id":5,"method":"Browser.close","sessionId":"PA"}"#,
        &[r#"1 {"id":5,"result":{},"sessionId":"PA"}"#])]
    fn a_clients_request_stays_inside_its_own_sessions(
        #[case] client: ClientId,
        #[case] request: &str,
        #[case] want: &[&str],
    ) {
        assert_eq!(
            lines(two_clients().client_sent(client, request.as_bytes())),
            want
        );
    }

    #[test]
    fn a_request_sent_before_the_session_exists_waits_for_it() {
        let mut mux = Mux::of(7);

        mux.join(AGENT);
        let early = mux.client_sent(AGENT, br#"{"id":1,"method":"Browser.getVersion"}"#);
        let attached = mux.browser_sent(br#"{"id":1,"result":{"sessionId":"A"}}"#);

        assert_eq!(early, []);
        assert_eq!(
            lines(attached),
            [r#"browser {"id":1,"method":"Browser.getVersion","sessionId":"A"}"#]
        );
    }

    #[test]
    fn a_client_that_leaves_takes_only_its_sessions_along() {
        let mut mux = two_clients();

        let detach = mux.leave(AGENT).into_iter().collect();

        assert_eq!(
            lines(detach),
            [r#"browser {"id":3,"method":"Target.detachFromTarget","params":{"sessionId":"A"}}"#]
        );
        assert_eq!(mux.browser_sent(br#"{"method":"m","sessionId":"PA"}"#), []);
        assert_eq!(
            mux.browser_sent(br#"{"method":"m","sessionId":"PB"}"#)
                .len(),
            1
        );
        assert!(!mux.agent_attached());
    }

    #[test]
    fn only_the_user_is_told_that_the_agent_drives() {
        let mut mux = two_clients();

        let on_t = || Action {
            target: Some("T".to_owned()),
            what: None,
        };

        let started = mux.acted(on_t(), 0);
        let again = mux.acted(on_t(), 1);

        assert_eq!(
            lines(started),
            [
                r#"2 {"method":"Overbridge.driving","params":{"driving":true,"stopped":false,"targetId":"T","steps":[],"count":0}}"#
            ]
        );
        assert_eq!(again, []);
    }

    #[test]
    fn after_stop_every_agent_request_is_refused_until_the_user_hands_back() {
        let mut mux = two_clients();
        let request = br#"{"id":5,"method":"Input.insertText","sessionId":"PA"}"#;

        mux.client_sent(USER, br#"{"method":"Overbridge.stop"}"#);
        let refused = mux.client_sent(AGENT, request);
        let unmoved = mux.acted(Action::default(), 1);
        let own = mux.client_sent(USER, br#"{"id":6,"method":"Page.reload","sessionId":"PB"}"#);
        mux.client_sent(USER, br#"{"method":"Overbridge.resume"}"#);
        let passed = mux.client_sent(AGENT, request);

        assert_eq!(
            lines(refused),
            [format!(
                r#"1 {{"id":5,"error":{{"code":-32000,"message":"{STOPPED}"}},"sessionId":"PA"}}"#
            )]
        );
        assert_eq!(unmoved, []);
        assert_eq!(own.len(), 1);
        assert_eq!(passed.len(), 2);
    }

    #[test]
    fn a_stopped_agent_still_releases_a_new_target() {
        let mut mux = two_clients();
        mux.client_sent(USER, br#"{"method":"Overbridge.stop"}"#);

        let out = mux.client_sent(
            AGENT,
            br#"{"id":5,"method":"Runtime.runIfWaitingForDebugger","sessionId":"PA"}"#,
        );

        assert!(
            lines(out).iter().any(
                |line| line.starts_with("browser ") && line.contains("runIfWaitingForDebugger")
            )
        );
    }

    #[rstest]
    #[case::stop("Overbridge.stop")]
    #[case::resume("Overbridge.resume")]
    fn an_agent_cannot_stop_or_hand_back(#[case] method: &str) {
        let mut mux = two_clients();

        let out = mux.client_sent(AGENT, format!(r#"{{"method":"{method}"}}"#).as_bytes());

        assert_eq!(out, []);
    }
}
