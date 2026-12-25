use std::time::Duration;

use ob_cli::{Env, GitCli};
use serde_json::Value;

const READ: Duration = Duration::from_secs(5);
const HAND: Duration = Duration::from_secs(30);
const REFRESH: Duration = Duration::from_secs(120);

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

pub(crate) fn fetch() -> Option<Value> {
    held(call("GET", "/view/worklist/rows", None, READ))
}

pub(crate) fn hand(body: &Value) -> Option<usize> {
    let answer = call(
        "POST",
        "/refresh/worklist/result",
        Some(body.to_string()),
        HAND,
    );
    let rows = held(answer)?.get("rows")?.as_u64()?;

    usize::try_from(rows).ok()
}

fn rows_to_show(call: &Call<'_>, local: &dyn Fn() -> Option<Value>) -> Option<Value> {
    let rows = || call("GET", "/view/worklist/rows");

    match rows() {
        Some((200, body)) => serde_json::from_str(&body).ok(),
        Some((404, _)) => {
            let _asked = call("POST", "/refresh/worklist");

            held(rows())
        }
        _ => local(),
    }
}

pub(crate) fn show(env: &Env) -> Result<String, &'static str> {
    let asked = |method: &str, path: &str| {
        let limit = if method == "POST" { REFRESH } else { READ };

        call(method, path, None, limit)
    };
    let cache = rows_to_show(&asked, &|| ob_cli::worklist_refresh::read_now(env, &GitCli))
        .ok_or("worklist: the work list is unavailable")?;

    Ok(ob_cli::worklist::show(env, &GitCli, &cache))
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
