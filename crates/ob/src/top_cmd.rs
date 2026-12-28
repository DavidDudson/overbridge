//! `top`, `top run` and `explore panel`: the top pane of `ob-top-run` on this process's terminal.

use std::io::{IsTerminal as _, Write as _};

use ob_cli::Env;

type Handled = Option<i32>;

/// None when no server answers.
fn top_refresh_served() -> ob_top_run::Serve {
    std::sync::Arc::new(|ws, force| {
        let client = obd_client::Client::from_env(
            |key| std::env::var(key).ok(),
            rustix::process::getuid().as_raw(),
            &std::env::temp_dir(),
            Vec::new(),
            std::time::SystemTime::now(),
        );
        let path = format!("/refresh/top/{ws}{}", if force { "?force=1" } else { "" });
        let opts = obd_client::CallOptions {
            timeout: Some(std::time::Duration::from_secs(270)),
            body: None,
        };
        let reply = client.call("POST", &path, &opts)?;

        match reply.status {
            200 => Some(Ok(())),
            // a refresh that failed on the server: its backoff applies, so a fallback `gh` storm would defeat it
            502 => Some(Err(serde_json::from_str::<serde_json::Value>(&reply.body)
                .ok()
                .and_then(|body| body.get("error")?.as_str().map(str::to_owned))
                .unwrap_or_else(|| "the server could not rebuild it".to_owned()))),
            _ => None,
        }
    })
}

pub(crate) fn usage_sample() -> Option<serde_json::Value> {
    server_view("/view/usage")
}

pub(crate) fn machine_view() -> Option<serde_json::Value> {
    server_view("/view/machine")
}

pub(crate) fn top_views() -> Option<serde_json::Value> {
    server_view("/view/top-data")
}

fn server_view(path: &str) -> Option<serde_json::Value> {
    let client = obd_client::Client::from_env(
        |key| std::env::var(key).ok(),
        rustix::process::getuid().as_raw(),
        &std::env::temp_dir(),
        Vec::new(),
        std::time::SystemTime::now(),
    );
    let opts = obd_client::CallOptions {
        timeout: Some(std::time::Duration::from_secs(2)),
        body: None,
    };
    let reply = client.call("GET", path, &opts)?;

    serde_json::from_str(&reply.body)
        .ok()
        .filter(|_| reply.status == 200)
}

/// None for another command of theirs.
pub(crate) fn run(args: &[std::ffi::OsString]) -> Handled {
    if ob::route(ob::TOP, args) != ob::Route::Rust {
        return None;
    }
    let words: Vec<String> = args
        .iter()
        .map(|arg| arg.to_str().map(str::to_owned))
        .collect::<Option<_>>()?;
    let env = Env::from_process()?;
    let var = |key: &str| std::env::var(key).ok();
    let mux = ob_life::tmux(&var, None, &[]);
    let own = super::self_command();
    let remove = |ws: &str| super::begin_removal(&env, &mux, &own, ws, None);
    let limit = std::time::Duration::from_secs(5);
    let cleanable =
        |ws: &str| ob_life::workspace_cleanable(&env, ws, limit, crate::worklist_cmd::top(ws));
    let kept = |ws: &str| ob_life::cleanup_refusal(&env, ws, limit, crate::worklist_cmd::top(ws));
    let prs = |urls: &[String]| ob_prs_run::menu_prs(&env, crate::worklist_cmd::list, urls);
    let (mut out, mut err) = (std::io::stdout(), std::io::stderr());
    let code = ob_top_run::run(
        &env,
        &words,
        &mut ob_top_run::RunIo {
            tops: &crate::worklist_cmd::top,
            mux: &mux,
            own: own.clone(),
            events: super::server_socket(),
            serve: top_refresh_served(),
            remove: &remove,
            cleanable: &cleanable,
            sample: &usage_sample,
            kept: &kept,
            prs: &prs,
            terminal: std::io::stdin().is_terminal() && std::io::stdout().is_terminal(),
            out: &mut out,
            err: &mut err,
        },
    );

    out.flush().unwrap_or_default();

    code
}
