//! `top run` and `top menu`: the window's button and menu commands, from `ob-top-run`.

use std::collections::BTreeSet;
use std::io::Write as _;

use ob_cli::Env;

type Handled = Option<i32>;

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
    let limit = std::time::Duration::from_secs(5);
    let kept = |ws: &str| ob_life::cleanup_refusal(&env, ws, limit, crate::worklist_cmd::top(ws));
    let prs = |urls: &[String]| {
        let probe = ob_view::read::Probe {
            now_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()
                .and_then(|since| u64::try_from(since.as_millis()).ok())
                .unwrap_or_default(),
            alive: &ob_fs::liveness::pid_alive,
        };
        let busy = ob_view::read::busy_prs(&env.meta(), probe, &ob_view::read::Tops::new())
            .unwrap_or_else(|fault| {
                // the menu still lists the PRs, none of them marked busy
                writeln!(std::io::stderr(), "overbridge: {fault}").unwrap_or_default();
                BTreeSet::new()
            });

        ob_prs_run::menu_prs(&env, crate::worklist_cmd::list, urls, &busy)
    };
    let (mut out, mut err) = (std::io::stdout(), std::io::stderr());
    let code = ob_top_run::run(
        &env,
        &words,
        &mut ob_top_run::RunIo {
            tops: &crate::worklist_cmd::top,
            kept: &kept,
            prs: &prs,
            out: &mut out,
            err: &mut err,
        },
    );

    out.flush().unwrap_or_default();

    code
}
