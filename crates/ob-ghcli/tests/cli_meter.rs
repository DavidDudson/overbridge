//! In a binary of its own: the spend ledger is one per process.

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::time::Duration;

use ob_ghcli::{GhCall, GhProcess, GhRunner as _};
use ob_meter::gh::{Resource, ledger};
use pretty_assertions::assert_eq;

#[test]
fn every_call_that_reaches_gh_is_charged() {
    let bin = tempfile::tempdir().unwrap();
    let gh = bin.path().join("gh");

    fs::write(
        &gh,
        "#!/bin/sh\ncase \"$1\" in run) exit 1;; issue) while :; do :; done;; esac\n",
    )
    .unwrap();
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
    let path = bin.path().to_str();

    for (command, limit_ms) in [("pr", 10_000), ("run", 10_000), ("issue", 100)] {
        let args = [command, "view"];
        let call = GhCall::new(&args, Duration::from_millis(limit_ms)).with_path(path);

        drop(GhProcess::default().run(&call));
    }

    let spent: Vec<(Resource, u64)> = ledger()
        .drain()
        .into_iter()
        .map(|row| (row.resource, row.spend.requests))
        .collect();

    assert_eq!(spent, [(Resource::GraphQl, 2), (Resource::Core, 1)]);
}
