//! `ob sandbox`: the would-prompt events of the observe-mode policy. It has no TypeScript command, so a failure is reported here.

use std::ffi::OsString;
use std::io::Write as _;

use ob::{Route, SANDBOX, route};
use ob_cli::Env;

fn epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

/// The exit code, or None when the words are not `sandbox`.
pub(crate) fn run(args: &[OsString]) -> Option<i32> {
    if route(SANDBOX, args) != Route::Rust {
        return None;
    }

    let refuse = |why: &str| {
        // a closed stderr cannot be reported anywhere
        writeln!(std::io::stderr(), "overbridge: {why}").unwrap_or_default();

        Some(1)
    };
    let Some(env) = Env::from_process() else {
        return refuse("cannot resolve the workspaces root");
    };
    let words: Option<Vec<&str>> = args.iter().skip(1).map(|word| word.to_str()).collect();
    let Some(words) = words else {
        return refuse("an argument is not valid UTF-8");
    };

    match ob_sandbox::report::run(&env.meta(), &words, epoch_ms()) {
        Ok(text) => {
            // a closed stdout cannot be reported anywhere
            write!(std::io::stdout(), "{text}").unwrap_or_default();

            Some(0)
        }
        Err(usage) => refuse(&usage.to_string()),
    }
}
