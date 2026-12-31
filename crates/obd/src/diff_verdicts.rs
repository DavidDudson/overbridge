//! The keys of a diff's change blocks, and the verdicts the diff itself does not give: a key change, a held finding and an
//! agent's stored verdict.

use std::collections::BTreeMap;
use std::path::Path;

use ob_diff::{DiffLine, FileDiff, LineKind};
use ob_proto::gui::{
    BlockNote, Decider, DiffNotes, DiffView, HeldMark, HunkNote, Judged, RepoDiff, Risk,
    VERDICTS_DIR,
};
use sha2::{Digest as _, Sha256};

/// The key bytes kept: enough that two blocks of one workspace never share a key by chance.
const KEY_BYTES: usize = 8;

/// One change block of the diff: its changed lines and the new-file lines it covers.
struct Block<'a> {
    lines: &'a [DiffLine],
    span: (usize, usize),
}

/// Stamps each block of `notes`, read from `diff`, with its key, unless it has one already.
pub(crate) fn key_notes(diff: &str, notes: &mut DiffNotes) {
    each_block(diff, notes, |path, item, block, note| {
        note.key
            .get_or_insert_with(|| key_of(path, item, block.lines));
    });
    number_repeats(notes);
}

/// Tells blocks with one key apart by their place among them. The number of copies is part of it, so a verdict does not
/// move to another copy when one is added or removed.
fn number_repeats(notes: &mut DiffNotes) {
    let mut copies: BTreeMap<String, usize> = BTreeMap::new();

    for key in blocks_mut(notes).filter_map(|block| block.key.as_ref()) {
        let count = copies.entry(key.clone()).or_default();
        *count = count.saturating_add(1);
    }

    let mut seen: BTreeMap<String, usize> = BTreeMap::new();

    for block in blocks_mut(notes) {
        let Some(key) = &block.key else {
            continue;
        };
        let of = copies.get(key).copied().unwrap_or_default();

        if of > 1 {
            let at = seen.entry(key.clone()).or_default();
            *at = at.saturating_add(1);
            block.key = Some(format!("{key}-{at}of{of}"));
        }
    }
}

/// Stamps each block of one hunk with the key its own enclosing item gives it, unless the notes do not line up.
pub(crate) fn key_hunk(
    path: &str,
    lines: &[DiffLine],
    said: &mut HunkNote,
    item: impl Fn(&[DiffLine]) -> Option<String>,
) {
    let blocks = blocks_of(lines);

    if blocks.len() != said.blocks.len() {
        return;
    }

    for (block, note) in blocks.iter().zip(&mut said.blocks) {
        note.key = Some(key_of(path, item(block.lines).as_deref(), block.lines));
    }
}

fn blocks_mut(notes: &mut DiffNotes) -> impl Iterator<Item = &mut BlockNote> {
    notes
        .files
        .iter_mut()
        .flat_map(|file| &mut file.hunks)
        .flat_map(|hunk| &mut hunk.blocks)
}

/// Fills the blocks no syntax rule judged: first from the marks on the view, then from the workspace's stored verdicts.
pub(crate) fn judge(meta: &Path, ws: &str, view: &mut DiffView) {
    let stored = stored(meta, ws);
    let DiffView {
        repos, held, risks, ..
    } = view;

    for repo in repos {
        let RepoDiff {
            repo: name,
            diff,
            notes: Some(notes),
            ..
        } = repo
        else {
            continue;
        };

        each_block(diff, notes, |path, _, block, note| {
            note.key = note.key.as_ref().map(|key| format!("{name}:{key}"));

            if note.judged.is_some() {
                return;
            }

            note.judged = marked((name, path), block.span, risks, held)
                .or_else(|| note.key.as_ref().and_then(|key| stored.get(key)).cloned());
        });
    }
}

fn stored(meta: &Path, ws: &str) -> BTreeMap<String, Judged> {
    let path = meta.join(VERDICTS_DIR).join(format!("{ws}.json"));

    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// The verdict of a key change or held finding that lies on the block. A mark only ever says it matters.
fn marked(
    (repo, path): (&str, &str),
    (first, last): (usize, usize),
    risks: &[Risk],
    held: &[HeldMark],
) -> Option<Judged> {
    let judged = |rule: &str, why: &str| Judged {
        matters: true,
        rule: rule.to_owned(),
        by: Decider::Agent,
        why: why.to_owned(),
    };
    let on_block = |from: u64, to: u64| {
        usize::try_from(from).is_ok_and(|from| from <= last)
            && usize::try_from(to).is_ok_and(|to| to >= first)
    };
    let risk = risks
        .iter()
        .filter(|risk| risk.repo == repo && risk.file == path)
        .find(|risk| risk.lines.is_none_or(|(from, to)| on_block(from, to)))
        .map(|risk| judged("key-change", &risk.why));

    risk.or_else(|| {
        held.iter()
            .filter(|mark| mark.repo == repo && mark.file == path)
            .find(|mark| (first..=last).contains(&mark.line))
            .map(|mark| judged("finding", &mark.summary))
    })
}

/// Calls `visit` with the path, enclosing item, lines and note of each block. A hunk whose notes do not match the
/// text is skipped, which leaves its blocks unjudged.
fn each_block(
    diff: &str,
    notes: &mut DiffNotes,
    mut visit: impl FnMut(&str, Option<&str>, Block<'_>, &mut BlockNote),
) {
    let files: Vec<FileDiff> = ob_diff::parse_diff(diff).unwrap_or_default();

    for (file_note, file) in notes.files.iter_mut().zip(&files) {
        if file_note.path != file.path {
            continue;
        }

        for (hunk_note, hunk) in file_note.hunks.iter_mut().zip(&file.hunks) {
            let blocks = blocks_of(&hunk.lines);

            if blocks.len() != hunk_note.blocks.len() {
                continue;
            }

            for (note, block) in hunk_note.blocks.iter_mut().zip(blocks) {
                visit(&file.path, hunk_note.item.as_deref(), block, note);
            }
        }
    }
}

fn blocks_of(lines: &[DiffLine]) -> Vec<Block<'_>> {
    let changed = |line: &DiffLine| line.kind != LineKind::Context;

    lines
        .chunk_by(|one, next| changed(one) == changed(next))
        .scan(0, |last_context, run| {
            let added = run.iter().filter(|line| line.kind == LineKind::Added);
            let span = added
                .clone()
                .map(|line| line.no)
                .min()
                .zip(added.map(|line| line.no).max());
            let is_block = run.first().is_some_and(changed);

            if !is_block {
                *last_context = run.last().map_or(*last_context, |line| line.no);
            }

            // a block that only removes lines sits just after the context line before it
            let after = last_context.saturating_add(1);

            Some(is_block.then(|| Block {
                lines: run,
                span: span.unwrap_or((after, after)),
            }))
        })
        .flatten()
        .collect()
}

fn key_of(path: &str, item: Option<&str>, lines: &[DiffLine]) -> String {
    let head = [path, item.unwrap_or_default()];
    let hash = lines
        .iter()
        .fold(
            head.iter().fold(Sha256::new(), |hash, part| {
                hash.chain_update(part).chain_update([0])
            }),
            |hash, line| {
                let sign: &[u8] = if line.kind == LineKind::Removed {
                    b"-"
                } else {
                    b"+"
                };

                hash.chain_update(sign)
                    .chain_update(&line.text)
                    .chain_update(b"\n")
            },
        )
        .finalize();

    ob_fs::hex(hash.iter().take(KEY_BYTES))
}

#[cfg(test)]
mod tests {
    use ob_proto::gui::FindingSeverity;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;
    use crate::diff_notes::notes_of;

    const DIFF: &str = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,5 +1,4 @@\n one\n-two\n+deux\n three\n-four\n five\n";

    fn view(diff: &str) -> DiffView {
        let settings = ob_config_run::diff_settings::Settings::defaults();
        let mut notes = notes_of(diff, &settings).expect("notes");
        key_notes(diff, &mut notes);

        DiffView {
            repos: vec![RepoDiff {
                repo: "app".to_owned(),
                diff: diff.to_owned(),
                base: None,
                notes: Some(notes),
                index: None,
                error: None,
            }],
            ..DiffView::default()
        }
    }

    fn blocks(view: &DiffView) -> Vec<&BlockNote> {
        view.repos
            .iter()
            .filter_map(|repo| repo.notes.as_ref())
            .flat_map(|notes| &notes.files)
            .flat_map(|file| &file.hunks)
            .flat_map(|hunk| &hunk.blocks)
            .collect()
    }

    fn rules(view: &DiffView) -> Vec<Option<&str>> {
        blocks(view)
            .into_iter()
            .map(|block| block.judged.as_ref().map(|judged| judged.rule.as_str()))
            .collect()
    }

    fn keys(diff: &str) -> Vec<Option<String>> {
        blocks(&view(diff))
            .into_iter()
            .map(|block| block.key.clone())
            .collect()
    }

    #[rstest]
    #[case::on_the_changed_line(Some((2, 2)), [Some("key-change"), None])]
    #[case::where_the_lines_were_removed(Some((4, 4)), [None, Some("key-change")])]
    #[case::the_whole_file(None, [Some("key-change"), Some("key-change")])]
    #[case::elsewhere(Some((9, 9)), [None, None])]
    fn a_key_change_marks_the_blocks_it_lies_on(
        #[case] lines: Option<(u64, u64)>,
        #[case] want: [Option<&str>; 2],
    ) {
        let mut view = view(DIFF);
        view.risks.push(Risk {
            repo: "app".to_owned(),
            file: "a.rs".to_owned(),
            lines,
            why: "core".to_owned(),
        });

        judge(Path::new("/nonexistent"), "w1", &mut view);

        assert_eq!(rules(&view), want);
    }

    #[test]
    fn copies_of_one_change_get_keys_of_their_own() {
        let twice = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,4 +1,2 @@\n one\n-check();\n two\n-check();\n";
        let found: Vec<String> = keys(twice).into_iter().flatten().collect();
        let ends: Vec<&str> = found
            .iter()
            .filter_map(|key| key.split_once('-').map(|(_, end)| end))
            .collect();

        assert_eq!(ends, ["1of2", "2of2"]);
    }

    #[test]
    fn a_stored_verdict_holds_until_its_block_changes_and_a_finding_outranks_it() {
        let meta = tempfile::tempdir().expect("meta");
        let first = keys(DIFF).into_iter().next().flatten().expect("key");
        std::fs::create_dir_all(meta.path().join(VERDICTS_DIR)).expect("dir");
        std::fs::write(
            meta.path().join(VERDICTS_DIR).join("w1.json"),
            format!(
                r#"{{"app:{first}":{{"matters":false,"rule":"routine","by":"agent","why":"rename"}}}}"#
            ),
        )
        .expect("verdicts");

        let mut same = view(DIFF);
        judge(meta.path(), "w1", &mut same);
        let mut changed = view(&DIFF.replace("+deux", "+zwei"));
        judge(meta.path(), "w1", &mut changed);
        let mut found = view(DIFF);
        found.held.push(HeldMark {
            repo: "app".to_owned(),
            file: "a.rs".to_owned(),
            line: 2,
            severity: FindingSeverity::Nit,
            keep: true,
            stale: false,
            summary: "off by one".to_owned(),
        });
        judge(meta.path(), "w1", &mut found);

        assert_eq!(rules(&same), [Some("routine"), None]);
        assert_eq!(rules(&changed), [None, None]);
        assert_eq!(rules(&found), [Some("finding"), None]);
    }
}
