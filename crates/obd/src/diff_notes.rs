//! The noise analysis of one repo's diff as the wire carries it. `ob-diff` decides; this only maps its answer.

use ob_config_run::diff_settings::Settings;
use ob_diff::{AnalyzedFile, AnalyzedHunk, Change, FocusOptions, Noise, Part, Stats};
use ob_proto::gui::{
    BlockNote, DiffCounts, DiffNotes, FileNote, HiddenCount, HideReason, HunkNote,
};

use crate::diff_matters::FileRules;

/// What `ob-diff` hides in `diff` under the repo's `diff` settings; none when it cannot tell.
pub(crate) fn notes_of(diff: &str, settings: &Settings) -> Option<DiffNotes> {
    let options = FocusOptions {
        generated: settings.generated.clone(),
        languages: crate::providers::DIFF,
        ..FocusOptions::default()
    };
    let files = ob_diff::analyze(&ob_diff::parse_diff(diff).ok()?, &options).ok()?;

    Some(DiffNotes {
        counts: counts_of(&ob_diff::stats_of(&files)),
        files: files.iter().map(|file| file_note(file, settings)).collect(),
        context: settings.context,
        relaxed_context: settings.relaxed,
    })
}

fn file_note(file: &AnalyzedFile, settings: &Settings) -> FileNote {
    let rules = FileRules::of(file, settings);

    FileNote {
        path: file.path.clone(),
        hidden: !ob_diff::show_file(file),
        reason: file.noise.map(reason_of),
        same_as: file.same_as.clone(),
        hunks: file
            .hunks
            .iter()
            .map(|hunk| hunk_note(hunk, &rules))
            .collect(),
        items: Vec::new(),
        text: Vec::new(),
        source: None,
    }
}

fn hunk_note(hunk: &AnalyzedHunk, rules: &FileRules) -> HunkNote {
    HunkNote {
        blocks: hunk
            .parts
            .iter()
            .filter_map(|part| match part {
                Part::Change(change) => Some(block_note(change, rules)),
                Part::Context(_) => None,
            })
            .collect(),
        item: None,
    }
}

fn block_note(change: &Change, rules: &FileRules) -> BlockNote {
    BlockNote {
        reason: change.noise.map(reason_of),
        note: change.note.clone(),
        key: None,
        judged: rules.block(change),
    }
}

fn counts_of(stats: &Stats) -> DiffCounts {
    DiffCounts {
        files: wide(stats.files),
        files_to_read: wide(stats.review),
        lines: wide(stats.lines),
        lines_to_read: wide(stats.review_lines),
        hidden: stats
            .hidden
            .iter()
            .map(|(noise, hidden)| HiddenCount {
                reason: reason_of(*noise),
                files: wide(hidden.files),
                blocks: wide(hidden.blocks),
                lines: wide(hidden.lines),
            })
            .collect(),
    }
}

fn wide(count: usize) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX)
}

const fn reason_of(noise: Noise) -> HideReason {
    match noise {
        Noise::Format => HideReason::Format,
        Noise::Imports => HideReason::Imports,
        Noise::Moved => HideReason::Moved,
        Noise::Comments => HideReason::Comments,
        Noise::Generated => HideReason::Generated,
        Noise::Renamed => HideReason::Renamed,
        Noise::Mode => HideReason::Mode,
        Noise::Tests => HideReason::Tests,
        Noise::Repeated => HideReason::Repeated,
        Noise::Docs => HideReason::Docs,
        Noise::Identifiers => HideReason::Identifiers,
        Noise::Threaded => HideReason::Threaded,
        Noise::Modifiers => HideReason::Modifiers,
        Noise::Mirrors => HideReason::Mirrors,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    const LOCK: &str = "diff --git a/Cargo.lock b/Cargo.lock\n--- a/Cargo.lock\n+++ b/Cargo.lock\n@@ -1 +1 @@\n-a\n+b\n";

    const MIXED: &str = "diff --git a/a.ts b/a.ts\n--- a/a.ts\n+++ b/a.ts\n@@ -1,4 +1,4 @@\n-import { one } from \"one\";\n+import { two } from \"two\";\n const keep = 1;\n-const total = 1;\n+const total = 2;\n done();\n";

    const IMPORTS: &str = "diff --git a/b.ts b/b.ts\n--- a/b.ts\n+++ b/b.ts\n@@ -1,2 +1,2 @@\n-import { one } from \"one\";\n+import { two } from \"two\";\n const keep = 1;\n";

    const RENAME: &str = "diff --git a/c.ts b/c.ts\n--- a/c.ts\n+++ b/c.ts\n@@ -1,6 +1,6 @@\n-use(before, 1);\n+use(after, 1);\n keep();\n-use(before, 2);\n+use(after, 2);\n keep();\n-use(before, 3);\n+use(after, 3);\n";

    const BINARY: &str =
        "diff --git a/i.png b/i.png\nindex 1..2 100644\nBinary files a/i.png and b/i.png differ\n";

    fn shown() -> BlockNote {
        BlockNote {
            reason: None,
            note: None,
            key: None,
            judged: None,
        }
    }

    fn hid(reason: HideReason) -> BlockNote {
        BlockNote {
            reason: Some(reason),
            note: None,
            key: None,
            judged: None,
        }
    }

    fn renamed_name() -> BlockNote {
        BlockNote {
            reason: Some(HideReason::Identifiers),
            note: Some("before\u{2192}after".to_owned()),
            key: None,
            judged: None,
        }
    }

    fn file(
        path: &str,
        hidden: bool,
        reason: Option<HideReason>,
        blocks: &[BlockNote],
    ) -> FileNote {
        FileNote {
            path: path.to_owned(),
            hidden,
            reason,
            same_as: None,
            items: Vec::new(),
            text: Vec::new(),
            source: None,
            hunks: if blocks.is_empty() {
                Vec::new()
            } else {
                vec![HunkNote {
                    blocks: blocks.to_vec(),
                    item: None,
                }]
            },
        }
    }

    #[rstest]
    #[case::a_generated_file(LOCK, file("Cargo.lock", true, Some(HideReason::Generated), &[shown()]))]
    #[case::one_hunk_with_two_verdicts(MIXED, file("a.ts", false, None, &[hid(HideReason::Imports), shown()]))]
    #[case::only_noise_blocks(IMPORTS, file("b.ts", true, None, &[hid(HideReason::Imports)]))]
    #[case::a_consistent_rename(RENAME, file("c.ts", true, None, &[renamed_name(), renamed_name(), renamed_name()]))]
    #[case::a_binary_file(BINARY, file("i.png", false, None, &[]))]
    fn each_file_and_block_says_why_it_is_hidden(#[case] diff: &str, #[case] want: FileNote) {
        assert_eq!(
            notes_of(diff, &Settings::defaults()).map(|notes| notes.files),
            Some(vec![want])
        );
    }

    #[test]
    fn the_counts_say_what_is_left_to_read_and_what_hid_the_rest() {
        let got =
            notes_of(&format!("{LOCK}{MIXED}"), &Settings::defaults()).map(|notes| notes.counts);

        assert_eq!(
            got,
            Some(DiffCounts {
                files: 2,
                files_to_read: 1,
                lines: 6,
                lines_to_read: 2,
                hidden: vec![
                    HiddenCount {
                        reason: HideReason::Generated,
                        files: 1,
                        blocks: 0,
                        lines: 2,
                    },
                    HiddenCount {
                        reason: HideReason::Imports,
                        files: 0,
                        blocks: 1,
                        lines: 2,
                    },
                ],
            })
        );
    }

    #[test]
    fn an_empty_diff_has_nothing_to_count() {
        let got = notes_of("", &Settings::defaults());

        assert_eq!(
            got.map(|notes| (notes.files.len(), notes.counts.lines)),
            Some((0, 0))
        );
    }
}
