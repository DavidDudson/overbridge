//! [`FORGE`]: this client behind the forge port, each call on its own runtime.

use ob_forge::{
    ClaimedPr, ContextReply, Forge, ForgeError, ForgeHost, GhReply, GhRequest, Graphql,
    LineComment, LocalContext,
};
use ob_meter::gh::LIMIT_FILE;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::runtime::Runtime;

use crate::api::read_locally;
use crate::bulk::{GhBulk, GhBulkPolicy};
use crate::client::{ClientConfig, GhClient};
use crate::cmd::{GhDeps, gh_command};
use crate::context_reads::ContextReads;
use crate::context_store::{PrContextStore, failed};
use crate::failed_log::check_report;
use crate::failure::GhFailure;
use crate::gates::failing_checks;
use crate::light::{build_light_queries, light_items, light_repository};
use crate::mention::{is_github_item, scan_mentions};
use crate::notif::NotifSource as _;
use crate::passthrough::{api_endpoint, api_read};
use crate::pending;
use crate::pr_diff::pr_diff_locally;
use crate::query::search_text;
use ob_ghcli::{RateGate, system_clock};

/// The forge port over this client.
pub const FORGE: Forge = Forge {
    command,
    read_locally: read,
    diff_locally: diff,
    context_locally: context,
    pending_find,
    pending_add_to,
    pending_submit,
    pending_withdraw: pending::withdraw,
    light_queries: build_light_queries,
    light_repository,
    light_items,
    api_read,
    api_endpoint,
    check_report,
    failing_checks,
    search_text,
    is_item_url: is_github_item,
    mention_scan,
};

/// The longest a mention scan may run before it is abandoned and recorded as failed.
const SCAN_TIMEOUT: Duration = Duration::from_secs(180);

fn pending_find(run: Graphql<'_>, slug: &str, number: u64) -> Result<ob_forge::Found, ForgeError> {
    Ok(pending::find(run, slug, number)?)
}

fn pending_add_to(
    run: Graphql<'_>,
    review: &str,
    comment: LineComment<'_>,
) -> Result<String, ForgeError> {
    pending::add_to(run, review, comment).map_err(|why| {
        if pending::unplaceable(&why) {
            ForgeError::Unplaceable(why.to_string())
        } else {
            why.into()
        }
    })
}

fn pending_submit(
    run: Graphql<'_>,
    review: &str,
    event: &str,
    body: &str,
) -> Result<(), ForgeError> {
    Ok(pending::submit(run, review, event, body)?)
}

/// The scan with this process's own client.
fn mention_scan(
    urls: &[String],
    known: &dyn Fn() -> Option<String>,
    keep: &dyn Fn(&str),
) -> Result<BTreeMap<String, String>, String> {
    let runtime = runtime().map_err(|why| why.to_string())?;
    let user_failed = |why: &dyn std::fmt::Display| format!("gh api user failed: {why}");

    runtime
        .block_on(async {
            tokio::time::timeout(SCAN_TIMEOUT, async {
                let gate = Arc::new(RateGate::for_process(system_clock()));
                let gh = GhClient::connect(ClientConfig::default(), gate)
                    .await
                    .map_err(|why| user_failed(&why))?;
                let me = if let Some(me) = known() {
                    me
                } else {
                    let reply = gh
                        .get("/user", &[])
                        .await
                        .map_err(|why| user_failed(&why))?;
                    let me = serde_json::from_str::<Value>(&reply.body)
                        .ok()
                        .and_then(|value| value.get("login")?.as_str().map(str::to_owned))
                        .filter(|login| reply.status == 200 && !login.is_empty())
                        .ok_or_else(|| user_failed(&format!("HTTP {}", reply.status)))?;
                    keep(&me);
                    me
                };

                scan_mentions(&gh, urls, &me).await
            })
            .await
        })
        .map_err(|_elapsed| {
            format!(
                "the mention scan took longer than {} s",
                SCAN_TIMEOUT.as_secs()
            )
        })?
}

fn runtime() -> std::io::Result<Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
}

/// A host as the command's deps: what no server answers is read here.
struct Hosted<'a>(&'a dyn ForgeHost);

impl GhDeps for Hosted<'_> {
    async fn ask(&self, req: &GhRequest) -> Result<GhReply, GhFailure> {
        match self.0.ask(req) {
            Some(reply) => Ok(reply),
            None => read_locally(req).await,
        }
    }

    async fn diff(&self, repo: &str, number: u64, fresh: bool) -> Result<String, String> {
        match self.0.diff(repo, number, fresh) {
            Some(read) => read,
            None => pr_diff_locally(repo, number, fresh).await,
        }
    }

    fn repo(&self) -> Option<String> {
        self.0.repo()
    }

    fn claimed(&self) -> Option<ClaimedPr> {
        self.0.claimed()
    }

    fn out(&self, text: &str) {
        self.0.out(text);
    }

    fn err(&self, text: &str) {
        self.0.err(text);
    }
}

fn command(args: &[String], host: &dyn ForgeHost) -> Result<i32, ForgeError> {
    let Ok(runtime) = runtime() else {
        return Err(ForgeError::Failed(
            "cannot start the async runtime".to_owned(),
        ));
    };

    Ok(runtime.block_on(gh_command(args, &Hosted(host)))?)
}

fn read(request: &GhRequest) -> Result<GhReply, ForgeError> {
    let runtime = runtime().map_err(|why| ForgeError::Failed(why.to_string()))?;

    Ok(runtime.block_on(read_locally(request))?)
}

fn diff(repo: &str, number: u64, fresh: bool) -> Result<String, String> {
    runtime()
        .map_err(|why| why.to_string())?
        .block_on(pr_diff_locally(repo, number, fresh))
}

/// The bundle files are shared, so what this builds the server serves next.
fn context(local: LocalContext<'_>, slug: &str, number: u64, fresh: bool) -> ContextReply {
    let LocalContext {
        meta,
        bare_of,
        runs,
        bots,
    } = local;
    let Ok(runtime) = runtime() else {
        return failed("could not start a runtime".to_owned(), false);
    };

    runtime.block_on(async {
        let gate = Arc::new(RateGate::new(system_clock()).with_marker(meta.join(LIMIT_FILE)));
        let client = match GhClient::connect(ClientConfig::default(), Arc::clone(&gate)).await {
            Ok(connected) => connected,
            Err(error) => return failed(error.to_string(), false),
        };
        let bulk = GhBulk::new(
            client,
            gate,
            system_clock(),
            GhBulkPolicy::default(),
            Duration::from_millis(100),
        );
        let store = PrContextStore::new(ContextReads::new(bulk, meta, bare_of, None, (runs, bots)));

        store.get(slug, number, fresh).await
    })
}
