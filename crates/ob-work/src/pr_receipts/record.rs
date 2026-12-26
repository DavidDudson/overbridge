//! What the manifest says, kept in the workspace's outcome record: each receipt with a reference that outlives the
//! scratch folder, and each benchmark's runs. Best effort: a record that cannot be written never fails the command.

use std::path::Path;

use ob_cli::Env;
use ob_fs::outcome::{self, Benchmark, clipped};
use ob_shellview::holds_secret;

use super::evidence::Folder;
use super::manifest::{Kind, Manifest, Receipt};

/// The record holds no credential.
fn safe(text: &str) -> String {
    if holds_secret(text) {
        "[redacted]".to_owned()
    } else {
        clipped(text)
    }
}

const fn word(kind: Kind) -> &'static str {
    match kind {
        Kind::Screenshot => "screenshot",
        Kind::Recording => "recording",
        Kind::Perf => "perf",
        Kind::Transcript => "transcript",
        Kind::Diagram => "diagram",
    }
}

/// The file at `path`, when it passes the checks publishing it would.
fn content(folder: &Folder, kind: Kind, path: &str) -> Option<Vec<u8>> {
    match kind {
        Kind::Screenshot => folder.picture(path).ok(),
        Kind::Recording => std::fs::read(folder.media(path, kind).ok()?.path).ok(),
        Kind::Transcript | Kind::Diagram => folder
            .text(path, outcome::MAX_FILE_BYTES)
            .ok()
            .map(String::into_bytes),
        Kind::Perf => None,
    }
}

fn kept(
    env: &Env,
    ws: &str,
    folder: &Folder,
    receipt: &Receipt,
    url: Option<&str>,
) -> outcome::Receipt {
    let waived = receipt.waived.as_deref().map(safe);
    let url = url.filter(|_| waived.is_none());
    let paths = [&receipt.before, &receipt.after].into_iter().flatten();
    let held: Vec<(&String, Option<Vec<u8>>)> = paths
        .map(|path| (path, content(folder, receipt.kind, path)))
        .collect();
    // pictures and text are shown in place, so they are copied even once published; a recording is only linked
    let files = held
        .iter()
        .filter(|_| url.is_none() || receipt.kind != Kind::Recording)
        .filter_map(|(path, bytes)| {
            let extension = Path::new(path)
                .extension()
                .and_then(|extension| extension.to_str())
                .filter(|extension| extension.chars().all(|ch| ch.is_ascii_alphanumeric()))
                .unwrap_or("bin");

            outcome::retain(&env.meta(), ws, bytes.as_deref()?, extension)
        })
        .collect();
    let unread = receipt.kind != Kind::Perf && held.iter().any(|(_, bytes)| bytes.is_none());
    let numbers = receipt
        .metrics
        .iter()
        .map(|metric| format!("{}{:?}{:?}", metric.name, metric.before, metric.after));
    let captured: Vec<u8> = held
        .iter()
        .map(|(path, bytes)| bytes.clone().unwrap_or_else(|| path.as_bytes().to_vec()))
        .chain(numbers.map(String::into_bytes))
        .flatten()
        .collect();

    outcome::Receipt {
        id: safe(&receipt.id),
        title: safe(&receipt.title),
        kind: word(receipt.kind).to_owned(),
        url: url.map(str::to_owned),
        files,
        waived,
        digest: (!unread).then(|| outcome::digest(&captured)),
    }
}

fn benchmarks(manifest: &Manifest) -> impl Iterator<Item = Benchmark> {
    manifest.receipts.iter().flat_map(|receipt| {
        receipt.metrics.iter().map(|metric| Benchmark {
            receipt: safe(&receipt.id),
            name: safe(&metric.name),
            unit: safe(&metric.unit),
            setup: safe(receipt.setup.as_deref().unwrap_or_default()),
            target: metric.target,
            before: metric.before.clone(),
            after: metric.after.clone(),
        })
    })
}

/// Record the manifest as read at `at`, with the artifact's `url` once it is published. `branch` names the layer
/// when it is not the claimed one.
pub(super) fn keep(
    env: &Env,
    (ws, repo, branch): (&str, &str, Option<&str>),
    (folder, manifest): (&Folder, &Manifest),
    url: Option<&str>,
    at: u64,
) {
    let receipts: Vec<_> = manifest
        .receipts
        .iter()
        .map(|receipt| kept(env, ws, folder, receipt, url))
        .collect();

    let meta = env.meta();
    let change = |layer: &mut outcome::Layer| {
        layer.receipts(receipts);
        layer.benchmarks(benchmarks(manifest));
    };

    drop(match branch {
        Some(branch) => outcome::update_branch(&meta, ws, (repo, branch), at, change),
        None => outcome::update(&meta, ws, repo, at, change),
    });
}
