use std::time::Duration;

use ob_cli::{Env, GitCli};
use serde_json::Value;

const READ: Duration = Duration::from_secs(5);
const HAND: Duration = Duration::from_secs(30);
const REFRESH: Duration = Duration::from_secs(120);

/// `worklist guess` and `worklist levels`: the printed text or the failure's message; None for other words.
pub(crate) fn answer(env: &Env, words: &[String]) -> Option<Result<String, String>> {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();

    match words.as_slice() {
        ["worklist", "guess", rest @ ..] => Some(
            ob_refresh::worklist_guess::run(
                &env.meta(),
                rest,
                ob_proc::under_agent(),
                (
                    ob::providers::LINKS,
                    &ob_refresh::worklist_board::CommandRunner,
                ),
            )
            .map_err(|err| err.to_string()),
        ),
        ["worklist", "levels", rest @ ..] => {
            Some(ob_refresh::worklist_levels::run(&env.meta(), rest).map_err(|err| err.to_string()))
        }
        _ => None,
    }
}

type Call<'a> = dyn Fn(&str, &str) -> Option<(u16, String)> + 'a;

fn call(method: &str, path: &str, body: Option<String>, limit: Duration) -> Option<(u16, String)> {
    let client = obd_client::Client::from_env(
        |key| std::env::var(key).ok(),
        rustix::process::getuid().as_raw(),
        &std::env::temp_dir(),
        Vec::new(),
        std::time::SystemTime::now(),
    );
    let opts = obd_client::CallOptions {
        timeout: Some(limit),
        body,
    };

    client
        .call(method, path, &opts)
        .map(|reply| (reply.status, reply.body))
}

fn held(answer: Option<(u16, String)>) -> Option<Value> {
    let (status, body) = answer?;

    serde_json::from_str(&body).ok().filter(|_| status == 200)
}

/// A batch of PRs waits on GitHub, so it gets longer than a held view.
const SHARED: Duration = Duration::from_secs(30);

pub(crate) fn shared_get(path: &str) -> Option<(u16, String)> {
    call("GET", path, None, SHARED)
}

pub(crate) fn shared_post(path: &str, body: &str) -> Option<(u16, String)> {
    // a whole list is read before a refresh answers
    let limit = if path.starts_with("/refresh/") {
        REFRESH
    } else {
        SHARED
    };

    call("POST", path, Some(body.to_owned()), limit)
}

pub(crate) fn fetch() -> Option<Value> {
    held(call("GET", "/view/worklist/rows", None, READ))
}

pub(crate) fn list(kind: &str) -> Option<Value> {
    held(call("GET", &format!("/view/prlist/{kind}"), None, READ))
}

pub(crate) fn old_list(kind: &str) -> Result<Option<Value>, String> {
    old(&format!("/view/prlist/{kind}"))
}

fn old(path: &str) -> Result<Option<Value>, String> {
    match call("GET", path, None, READ) {
        Some((404, _)) => Ok(None),
        answer => answered(answer, "no server")
            .and_then(|body| serde_json::from_str(&body).map_err(|err| err.to_string()))
            .map(Some),
    }
}

pub(crate) fn hand_list(kind: &str, body: &Value) -> Result<usize, String> {
    saved(call(
        "POST",
        &format!("/refresh/prlist/{kind}/result"),
        Some(body.to_string()),
        HAND,
    ))
}

pub(crate) fn top(ws: &str) -> Option<Value> {
    held(call("GET", &format!("/view/top-data/{ws}"), None, READ))
}

pub(crate) fn old_top(ws: &str) -> Result<Option<Value>, String> {
    old(&format!("/view/top-data/{ws}"))
}

pub(crate) fn hand_top(ws: &str, cache: &Value) -> Result<(), String> {
    answered(
        call(
            "POST",
            &format!("/refresh/top/{ws}/result"),
            Some(cache.to_string()),
            HAND,
        ),
        "the server did not answer (timed out or stopped)",
    )
    .map(drop)
}

fn answered(answer: Option<(u16, String)>, silence: &str) -> Result<String, String> {
    match answer {
        Some((200, body)) => Ok(body),
        Some((status, _)) => Err(format!("the server answered HTTP {status}")),
        None => Err(silence.to_owned()),
    }
}

fn saved(answer: Option<(u16, String)>) -> Result<usize, String> {
    let body = answered(answer, "the server did not answer (timed out or stopped)")?;

    serde_json::from_str::<Value>(&body)
        .ok()
        .and_then(|reply| reply.get("rows")?.as_u64())
        .and_then(|rows| usize::try_from(rows).ok())
        .ok_or_else(|| "the server gave an unreadable answer".to_owned())
}

pub(crate) fn reach() -> Result<(), String> {
    if std::env::var("OVERBRIDGE_NO_SERVER").is_ok_and(|value| !value.is_empty()) {
        return Err("the server is off (OVERBRIDGE_NO_SERVER)".to_owned());
    }

    answered(call("GET", "/status", None, READ), "no server").map(drop)
}

pub(crate) fn hand(body: &Value) -> Result<usize, String> {
    saved(call(
        "POST",
        "/refresh/worklist/result",
        Some(body.to_string()),
        HAND,
    ))
}

fn rows_to_show(call: &Call<'_>, local: &dyn Fn() -> Option<Value>) -> Option<Value> {
    let rows = || call("GET", "/view/worklist/rows");

    match rows() {
        Some((200, body)) => serde_json::from_str(&body).ok(),
        Some((404, _)) => {
            let _asked = call("POST", "/refresh/worklist");

            held(rows()).or_else(local)
        }
        _ => local(),
    }
}

pub(crate) fn show(env: &Env) -> Result<String, &'static str> {
    let asked = |method: &str, path: &str| {
        let limit = if method == "POST" { REFRESH } else { READ };

        call(method, path, None, limit)
    };
    let cache = rows_to_show(&asked, &|| {
        ob_refresh::worklist_refresh::read_now(
            env,
            ob::providers::BOTS,
            &GitCli,
            ob::providers::WORK,
        )
    })
    .ok_or("worklist: the work list is unavailable")?;

    Ok(ob_refresh::worklist::show(env, &GitCli, &cache))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    #[test]
    fn an_empty_server_is_asked_to_refresh_and_read_again() {
        let calls = RefCell::new(Vec::new());
        let call = |method: &str, path: &str| {
            calls.borrow_mut().push(format!("{method} {path}"));

            match calls.borrow().len() {
                1 => Some((404, String::new())),
                2 => Some((200, "{}".to_owned())),
                _ => Some((200, r#"{"at":7}"#.to_owned())),
            }
        };

        let got = rows_to_show(&call, &|| None);

        assert_eq!(
            (got, calls.into_inner()),
            (
                Some(serde_json::json!({"at": 7})),
                vec![
                    "GET /view/worklist/rows".to_owned(),
                    "POST /refresh/worklist".to_owned(),
                    "GET /view/worklist/rows".to_owned()
                ]
            )
        );
    }

    #[test]
    fn a_server_that_still_has_no_list_after_a_refresh_is_read_around() {
        let empty = |_: &str, _: &str| Some((404, String::new()));

        assert_eq!(
            rows_to_show(&empty, &|| Some(serde_json::json!({"at": 1}))),
            Some(serde_json::json!({"at": 1}))
        );
    }

    #[test]
    fn a_result_that_is_not_saved_names_why() {
        assert_eq!(
            [
                saved(None),
                saved(Some((409, String::new()))),
                saved(Some((200, r#"{"rows":2}"#.to_owned())))
            ],
            [
                Err("the server did not answer (timed out or stopped)".to_owned()),
                Err("the server answered HTTP 409".to_owned()),
                Ok(2)
            ]
        );
    }

    #[test]
    fn with_no_server_the_list_is_read_in_process_or_not_at_all() {
        let down = |_: &str, _: &str| None;

        assert_eq!(
            (
                rows_to_show(&down, &|| Some(serde_json::json!({"at": 1}))),
                rows_to_show(&down, &|| None)
            ),
            (Some(serde_json::json!({"at": 1})), None)
        );
    }
}
