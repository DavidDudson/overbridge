//! [`FORGE`]: this client behind the forge port, each call on its own runtime.

use ob_forge::{
    ClaimedPr, ContextReply, Forge, ForgeError, ForgeHost, GhReply, GhRequest, LocalContext,
};
use ob_meter::gh::LIMIT_FILE;
use std::sync::Arc;
use std::time::Duration;
use tokio::runtime::Runtime;

use crate::api::read_locally;
use crate::bulk::{GhBulk, GhBulkPolicy};
use crate::client::{ClientConfig, GhClient};
use crate::cmd::{GhDeps, gh_command};
use crate::context_reads::ContextReads;
use crate::context_store::{PrContextStore, failed};
use crate::failure::GhFailure;
use crate::pr_diff::pr_diff_locally;
use crate::rate::{RateGate, system_clock};

/// The forge port over this client.
pub const FORGE: Forge = Forge {
    command,
    read_locally: read,
    diff_locally: diff,
    context_locally: context,
};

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
