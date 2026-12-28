//! The agent of a workspace on obd, for a machine with no tmux to hold its pane.

use std::time::Duration;

use ob_ws::LaunchRole;
use serde_json::{Value, json};

use crate::hosted::{Reply, SessionApi};

/// How long to wait before each retry: a server just revived may not serve the route yet.
const RETRY_DELAYS_MS: [u64; 4] = [250, 500, 1000, 2000];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ensured {
    Started,
    /// A session already runs, so nothing was sent to it.
    Running,
}

/// Start the agent of `ws` unless its session runs.
pub(crate) fn ensure(
    api: &dyn SessionApi,
    pause: &dyn Fn(Duration),
    ws: &str,
    (prompt, resume, role): (Option<&str>, bool, LaunchRole),
) -> Result<Ensured, String> {
    let path = format!("/agent/ensure/{ws}");
    let mut body = json!({ "prompt": prompt.unwrap_or_default(), "resume": resume });
    if let (LaunchRole::CheckWake, Some(fields)) = (role, body.as_object_mut()) {
        fields.insert("checkWake".to_owned(), Value::Bool(true));
    }
    let body = body.to_string();
    let ask = || api.call("POST", &path, Some(body.as_bytes()));
    let answered = |reply: &Option<Reply>| reply.as_ref().is_some_and(|reply| reply.status != 404);

    api.revive();
    let reply = RETRY_DELAYS_MS.iter().fold(ask(), |reply, delay| {
        if answered(&reply) {
            return reply;
        }
        pause(Duration::from_millis(*delay));

        ask()
    });

    let Some(reply) = reply else {
        return Err("the server did not answer".to_owned());
    };
    let body: Value = serde_json::from_str(&reply.body).unwrap_or_default();

    if reply.status != 200 {
        return Err(body.get("error").and_then(Value::as_str).map_or_else(
            || format!("the server answered {}", reply.status),
            str::to_owned,
        ));
    }

    Ok(if body.get("started") == Some(&Value::Bool(false)) {
        Ensured::Running
    } else {
        Ensured::Started
    })
}

/// End every session of `ws`, so no supervisor starts its agent again. False when the server did not confirm it.
pub(crate) fn end(api: &dyn SessionApi, ws: &str) -> bool {
    api.call("POST", &format!("/session/workspace/{ws}/reap"), None)
        .is_some_and(|reply| reply.status == 200)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::io::Read;

    use ob_ws::LaunchRole;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::{Ensured, ensure};
    use crate::hosted::{Reply, SessionApi};

    /// Answers each call with the next scripted reply.
    struct Scripted {
        replies: RefCell<Vec<Option<(u16, &'static str)>>>,
        sent: RefCell<Vec<String>>,
    }

    impl SessionApi for Scripted {
        fn call(&self, method: &str, path: &str, body: Option<&[u8]>) -> Option<Reply> {
            let body = String::from_utf8_lossy(body.unwrap_or_default()).into_owned();

            self.sent
                .borrow_mut()
                .push(format!("{method} {path} {body}"));
            self.replies
                .borrow_mut()
                .remove(0)
                .map(|(status, body)| Reply {
                    status,
                    body: body.to_owned(),
                })
        }

        fn attach(&self, _ws: &str) -> Option<Box<dyn Read>> {
            None
        }
    }

    #[test]
    fn a_check_wake_asks_for_its_own_launch_settings() {
        let api = Scripted {
            replies: RefCell::new(vec![Some((200, "{}"))]),
            sent: RefCell::default(),
        };

        let got = ensure(
            &api,
            &|_delay| (),
            "w1",
            (None, true, LaunchRole::CheckWake),
        );

        assert_eq!(
            (got, api.sent.borrow().first().map(String::as_str)),
            (
                Ok(Ensured::Started),
                Some(r#"POST /agent/ensure/w1 {"prompt":"","resume":true,"checkWake":true}"#)
            )
        );
    }

    #[rstest]
    #[case::started(vec![Some((200, r#"{"started":true}"#))], Ok(Ensured::Started), 1)]
    #[case::running(vec![Some((200, r#"{"started":false}"#))], Ok(Ensured::Running), 1)]
    #[case::after_a_revive(
        vec![None, Some((404, "{}")), Some((200, "{}"))],
        Ok(Ensured::Started),
        3
    )]
    #[case::refused(
        vec![Some((502, r#"{"error":"no launch"}"#))],
        Err("no launch".to_owned()),
        1
    )]
    #[case::never_answered(
        vec![None, None, None, None, None],
        Err("the server did not answer".to_owned()),
        5
    )]
    fn an_answer_decides_the_outcome(
        #[case] replies: Vec<Option<(u16, &'static str)>>,
        #[case] want: Result<Ensured, String>,
        #[case] calls: usize,
    ) {
        let api = Scripted {
            replies: RefCell::new(replies),
            sent: RefCell::default(),
        };

        let got = ensure(
            &api,
            &|_delay| (),
            "w1",
            (Some("go"), false, LaunchRole::Implementer),
        );

        assert_eq!((got, api.sent.borrow().len()), (want, calls));
        assert_eq!(
            api.sent.borrow().first().map(String::as_str),
            Some(r#"POST /agent/ensure/w1 {"prompt":"go","resume":false}"#)
        );
    }
}
