//! `ob providers ls`: the providers of a checkout, whether each is active and why.

use std::ffi::OsString;
use std::io::Write as _;

use ob::providers::PROVIDERS;
use ob_cli::{Env, GitCli};
use ob_detect::{Report, gather, report};
use ob_provider::{Activation, Marker, Source};

const USAGE: &str = "usage: overbridge providers ls [<path>] [--json]";

struct Flags<'a> {
    path: Option<&'a str>,
    json: bool,
}

fn parse(words: &[String]) -> Option<Flags<'_>> {
    words.iter().try_fold(
        Flags {
            path: None,
            json: false,
        },
        |flags, word| match word.as_str() {
            "--json" => Some(Flags {
                json: true,
                ..flags
            }),
            path if !path.starts_with('-') && flags.path.is_none() => Some(Flags {
                path: Some(path),
                ..flags
            }),
            _ => None,
        },
    )
}

fn reason(row: &Activation) -> String {
    let why = match (row.source, row.marker) {
        (Source::Declared, Some(Marker::Setting(key, value))) => format!("{key} is {value}"),
        (Source::Declared, _) => "the config names another".to_owned(),
        (Source::Root, _) => "set by the root config".to_owned(),
        (Source::Repo, _) => "set by the repo file".to_owned(),
        (Source::Detected, Some(marker)) => format!("detected: {}", shown(marker)),
        (Source::Detected | Source::Default, _) => "no marker".to_owned(),
    };

    if row.refused {
        format!("{why} (the repo file cannot disable it)")
    } else {
        why
    }
}

fn shown(marker: Marker) -> String {
    match marker {
        Marker::File(glob) => glob.to_owned(),
        Marker::Dependency(name) => format!("dependency {name}"),
        Marker::RemoteHost(host) => format!("remote on {host}"),
        Marker::ConfigKey(key) => format!("{key} is set"),
        Marker::BotLogin(login) => format!("comments by {login}"),
        Marker::Setting(key, value) => format!("{key} is {value}"),
    }
}

fn table(listing: &Report) -> String {
    let width = listing
        .providers
        .iter()
        .map(|row| row.id.len())
        .max()
        .unwrap_or_default();
    let rows = listing.providers.iter().map(|row| {
        let state = if row.active { "active" } else { "inactive" };
        let kind = serde_json::to_value(row.kind)
            .ok()
            .and_then(|kind| kind.as_str().map(str::to_owned))
            .unwrap_or_default();

        format!("{:width$}  {kind:8}  {state:8}  {}\n", row.id, reason(row))
    });
    let unknown = listing
        .unknown
        .iter()
        .map(|name| format!("providers.{}: no such provider\n", name.escape_debug()));

    rows.chain(unknown).collect()
}

fn list(env: &Env, words: &[String]) -> Result<String, String> {
    let flags = parse(words).ok_or_else(|| USAGE.to_owned())?;
    let read = ob_config_run::provider_config(env, &GitCli, flags.path)?;
    let listing = report(
        PROVIDERS,
        &gather(PROVIDERS, &read.dir),
        &read.config,
        &read.overrides,
    );

    if flags.json {
        serde_json::to_string(&listing)
            .map(|text| format!("{text}\n"))
            .map_err(|why| why.to_string())
    } else {
        Ok(table(&listing))
    }
}

/// None when the command is not `providers`.
pub(crate) fn run(args: &[OsString]) -> Option<i32> {
    let (first, rest) = args.split_first()?;

    if first != "providers" {
        return None;
    }

    let words: Vec<String> = rest
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let listed = match (
        Env::from_process(PROVIDERS.vocabulary()),
        words.split_first(),
    ) {
        (None, _) => Err("HOME is not set".to_owned()),
        (Some(env), Some((verb, rest))) if verb == "ls" || verb == "list" => list(&env, rest),
        _ => Err(USAGE.to_owned()),
    };

    Some(match listed {
        Ok(text) => i32::from(std::io::stdout().write_all(text.as_bytes()).is_err()),
        Err(why) => {
            // a closed stderr cannot be reported anywhere
            writeln!(std::io::stderr(), "overbridge: {why}").unwrap_or_default();

            1
        }
    })
}
