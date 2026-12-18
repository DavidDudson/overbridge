//! No overbridge code runs `git rebase` or `git pull --rebase` except `sync-main --rebase`, which runs in the workspace's own worktree.
//!
//! The guard (`shared_git.rs`) refuses an agent's rebase aimed at a shared checkout; this keeps overbridge's own code from doing what
//! the guard bans: a new rebase or rebasing pull in the sources fails here until it is read and added to the list.

use std::fs;
use std::path::{Path, PathBuf};

/// The sources of every crate and of the TypeScript CLI, without tests, goldens and the guard's own rules.
fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();

        if path.is_dir() {
            if !matches!(
                name.as_str(),
                "tests" | "target" | "node_modules" | "golden" | "fixtures" | "ob-guard"
            ) {
                sources(&path, found);
            }
        } else if path
            .extension()
            .is_some_and(|ext| ext == "rs" || ext == "ts")
            && !path.file_stem().is_some_and(|stem| {
                let stem = stem.to_string_lossy();
                stem.ends_with("test") || stem.ends_with("tests")
            })
            && name != "corpus.rs"
        {
            found.push(path);
        }
    }
}

fn rebases_with_git(text: &str) -> bool {
    let argv = text.lines().any(|line| {
        line.contains("\"rebase\"") && (line.contains("git(") || line.contains("\"git\""))
    });

    argv || (text.contains("\"pull\"") && text.contains("\"--rebase\""))
}

#[test]
fn only_sync_main_rebases_and_only_in_a_worktree() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();

    sources(&repo.join("crates"), &mut files);
    sources(&repo.join("src"), &mut files);

    let mut hits: Vec<String> = files
        .iter()
        .filter(|file| fs::read_to_string(file).is_ok_and(|text| rebases_with_git(&text)))
        .filter_map(|file| {
            file.strip_prefix(&repo)
                .ok()
                .map(|rel| rel.display().to_string().replace("/../", "/"))
        })
        .collect();

    hits.sort();

    assert_eq!(hits, ["crates/ob-work/src/sync_main.rs"]);
}
