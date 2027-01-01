//! `overbridge rm <name> --begin [--cause <cause>]`: refuse on unsaved work, mark removing, start the detached
//! worker.

use std::io::Write as _;
use std::path::Path;

use ob_proto::state_view::{self, Record, StateError, Workspaces};

use crate::Ctx;
use crate::args::parse;
use crate::failure::Failure;
use crate::hosted::SessionApi;
use crate::layout::own_command;
use crate::review_dismiss::{held_key, keep_closed};
use crate::rm_begin::{Begin, BeginIo, begin_removal, worker_spawner};
use crate::rm_cache::held_value;
use crate::rm_unsaved::read_again;

const USAGE: &str = "usage: overbridge rm <name> --begin [--cause cleanup|kill|watching]";

/// The causes a frontend may credit a removal to.
const CAUSES: [&str; 3] = ["cleanup", "kill", "watching"];

/// `overbridge rm <name> --begin`.
pub(crate) fn run(ctx: &Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(words, &["cause"], &["begin"])?;
    let [name] = parsed.positionals.as_slice() else {
        return Err(Failure::say(USAGE));
    };
    let cause = parsed.value("cause");

    if cause.is_some_and(|given| !CAUSES.contains(&given)) {
        return Err(Failure::say(USAGE));
    }
    check_claims(&ctx.env.meta(), name).map_err(|fault| Failure::say(fault.to_string()))?;
    let spawn = worker_spawner(ctx.env, own_command(ctx));
    let review = held_key(&ctx.env.meta(), name);

    begin_removal(
        ctx.env,
        name,
        &Begin { cause },
        &BeginIo {
            now_ms: ctx.now_ms,
            spawn: &spawn,
            top: &|held| {
                let obd = ctx.obd.map(|api| -> &dyn SessionApi { api });

                held_value(obd, held).or_else(|| {
                    read_again(ctx.env, ctx.bots, held, ctx.tops, obd)
                        .unwrap_or_else(|fault| {
                            writeln!(std::io::stderr(), "overbridge: {fault}").unwrap_or_default();
                            None
                        })
                        .map(serde_json::Value::Object)
                })
            },
        },
    )
    .map_err(|fault| Failure::say(fault.to_string()))?;

    review.map_or(Ok(()), |key| keep_closed(&ctx.env.meta(), &key).map(drop))
}

/// Refuses a removal over a damaged claim of `name`, before anything is marked.
fn check_claims(meta: &Path, name: &str) -> Result<(), StateError> {
    state_view::read(std::fs::read_to_string(meta.join("state.json")))?
        .as_ref()
        .map(Workspaces::of)
        .transpose()?
        .map(|all| all.record(name))
        .transpose()?
        .flatten()
        .map_or(Ok(()), Record::check)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_claim_stops_a_removal() {
        let meta = tempfile::tempdir().expect("meta");
        std::fs::write(
            meta.path().join("state.json"),
            r#"{"workspaces":{"w":{"repos":{"app":{"pr":-1}}}}}"#,
        )
        .expect("state");

        assert_eq!(
            ["w", "other"].map(|name| check_claims(meta.path(), name)
                .err()
                .map(|fault| fault.to_string())),
            [
                Some(
                    "state.json: workspaces.w.repos.app.pr is a number, not a PR number".to_owned()
                ),
                None,
            ]
        );
    }
}
