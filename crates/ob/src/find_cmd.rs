use std::io::Write as _;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_cli::Env;
use ob_fs::liveness::pid_alive;
use ob_view::read::{Probe, view};

use super::Handled;

fn served(path: &str) -> Option<String> {
    let client = obd_client::Client::from_env(
        |key| std::env::var(key).ok(),
        rustix::process::getuid().as_raw(),
        &std::env::temp_dir(),
        Vec::new(),
        SystemTime::now(),
    );
    let opts = obd_client::CallOptions {
        timeout: Some(Duration::from_secs(2)),
        body: None,
    };
    let reply = client.call("GET", &format!("/{path}"), &opts)?;

    (reply.status == 200).then_some(reply.body)
}

fn local(env: &Env, path: &str) -> Result<String, String> {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| u64::try_from(since.as_millis()).ok())
        .unwrap_or_default();
    let probe = Probe {
        now_ms,
        alive: &pid_alive,
    };

    view(
        &env.meta(),
        path.trim_start_matches("view/"),
        probe,
        ob::providers::BOTS,
    )
    .map(|model| model.to_string())
    .map_err(|why| why.to_string())
}

fn answer(args: &[std::ffi::OsString]) -> Result<String, String> {
    let words: Vec<&str> = args
        .iter()
        .skip(1)
        .filter_map(|arg| arg.to_str())
        .filter(|word| *word != "--json")
        .collect();
    let query = words.join(" ");

    if query.trim().is_empty() {
        return Err("find needs a query".to_owned());
    }
    let env = Env::from_process(ob::providers::PROVIDERS.vocabulary())
        .ok_or("cannot find the overbridge root")?;
    let path = format!("view/find/{}", obd_client::encode_component(&query));

    served(&path).map_or_else(|| local(&env, &path), Ok)
}

pub(crate) fn run(args: &[std::ffi::OsString]) -> Handled {
    if ob::route(ob::FIND, args) != ob::Route::Rust {
        return None;
    }

    Some(match answer(args) {
        Ok(body) => {
            writeln!(std::io::stdout(), "{body}").unwrap_or_default();

            0
        }
        Err(why) => {
            writeln!(std::io::stderr(), "overbridge: {why}").unwrap_or_default();

            1
        }
    })
}
