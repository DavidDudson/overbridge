//! Routes one debugging pipe between several clients, each in a browser session of its own.
//!
//! The browser keeps them apart: every client gets one from `Target.attachToBrowserTarget`, so its replies, events and pages carry
//! a session id no other client owns. A client never sees that id and cannot name another's.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::hold::{Verdict, judge, refusal};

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
    /// An agent acted, on this target when it was inside a page.
    Acted(Option<String>),
}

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

    /// What the agent is doing, told to every user client.
    pub(crate) fn set_driving(&mut self, driving: Driving) -> Vec<Out> {
        if driving == self.driving {
            return Vec::new();
        }

        self.driving = driving;

        let target = self.target();
        let event = wire(&json!({
            "method": "Overbridge.driving",
            "params": {"driving": self.driving != Driving::Idle, "targetId": target},
        }));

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

        if let Some(request) = &request
            && text(request, "/method") == Some("Overbridge.hello")
        {
            return self.hello(id, request);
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

        let target = self.target();

        vec![Out::Client(
            id,
            wire(&json!({
                "method": "Overbridge.hello",
                "params": {"pid": self.pid, "driving": self.driving != Driving::Idle, "targetId": target},
            })),
        )]
    }

    fn owns(&self, id: ClientId, session: &str) -> bool {
        self.owners.get(session) == Some(&id)
    }

    fn send(&mut self, id: ClientId, mut request: Value) -> Vec<Out> {
        let Some(client) = self.clients.get_mut(&id) else {
            return Vec::new();
        };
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

        let acted = (acts(&method) && !self.clients.get(&id).is_some_and(|client| client.user))
            .then(|| {
                Out::Acted(
                    envelope_session
                        .as_ref()
                        .and_then(|session| self.targets.get(session))
                        .cloned(),
                )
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
                Out::Acted(target) => format!("acted {}", target.unwrap_or_default()),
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

        let started = mux.set_driving(Driving::On(Some("T".to_owned())));
        let again = mux.set_driving(Driving::On(Some("T".to_owned())));

        assert_eq!(
            lines(started),
            [r#"2 {"method":"Overbridge.driving","params":{"driving":true,"targetId":"T"}}"#]
        );
        assert_eq!(again, []);
    }
}
