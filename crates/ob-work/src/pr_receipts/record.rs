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

/// A copy of the file at `path`, when it passes the checks publishing it would.
fn copy(env: &Env, ws: &str, folder: &Folder, kind: Kind, path: &str) -> Option<String> {
    let bytes = match kind {
        Kind::Screenshot => folder.picture(path).ok()?,
        Kind::Recording => std::fs::read(folder.media(path, kind).ok()?.path).ok()?,
        Kind::Transcript | Kind::Diagram => folder
            .text(path, outcome::MAX_FILE_BYTES)
            .ok()?
            .into_bytes(),
        Kind::Perf => return None,
    };
    let extension = Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .filter(|extension| extension.chars().all(|ch| ch.is_ascii_alphanumeric()))
        .unwrap_or("bin");

    outcome::retain(&env.meta(), ws, &bytes, extension)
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
    // the published artifact is the durable reference; without one, keep copies
    let files = [&receipt.before, &receipt.after]
        .into_iter()
        .flatten()
        .filter(|_| url.is_none())
        .filter_map(|path| copy(env, ws, folder, receipt.kind, path))
        .collect();

    outcome::Receipt {
        id: safe(&receipt.id),
        title: safe(&receipt.title),
        kind: word(receipt.kind).to_owned(),
        url: url.map(str::to_owned),
        files,
        waived,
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

/// Record the manifest as read at `at`, with the artifact's `url` once it is published.
pub(super) fn keep(
    env: &Env,
    (ws, repo): (&str, &str),
    (folder, manifest): (&Folder, &Manifest),
    url: Option<&str>,
    at: u64,
) {
    let receipts: Vec<_> = manifest
        .receipts
        .iter()
        .map(|receipt| kept(env, ws, folder, receipt, url))
        .collect();

    drop(outcome::update(&env.meta(), ws, repo, at, |layer| {
        layer.receipts(receipts);
        layer.benchmarks(benchmarks(manifest));
    }));
}
