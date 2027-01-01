//! Focus by function: each hunk is padded with its file's unchanged text, so a changed item is drawn whole and the
//! others fold away, `Signatures` picking which of their naming lines stay. Patches are still built from the
//! unpadded hunks.

use std::cmp::Reverse;
use std::ops::{Range, RangeInclusive};

use ob_diff::{DiffLine, FileDiff, FileStatus, Hunk, LineKind};
use ob_proto::gui::{ItemSpan, SourceNote};

use crate::prefs::Signatures;

/// A longer item keeps only its context lines; the rest opens from its gaps.
pub(crate) const ITEM_LIMIT: usize = 200;

/// Per hunk, the lines of it that the diff itself holds.
pub(crate) type Own = Vec<Range<usize>>;

struct Header {
    old: (usize, usize),
    new: (usize, usize),
}

fn range(text: &str) -> Option<(usize, usize)> {
    let mut parts = text.split(',');
    let start = parts.next()?.parse().ok()?;
    let count = parts.next().map_or(Some(1), |count| count.parse().ok())?;
    Some((start, count))
}

fn header(text: &str) -> Option<Header> {
    let (ranges, _) = text.strip_prefix("@@ -")?.split_once(" @@")?;
    let (old, new) = ranges.split_once(" +")?;
    Some(Header {
        old: range(old)?,
        new: range(new)?,
    })
}

fn line(number: u32) -> usize {
    usize::try_from(number).unwrap_or(usize::MAX)
}

/// The new-side line each line of `lines` stands at: its own, or for a removal the one after it.
pub(crate) fn places(first: usize, lines: &[DiffLine]) -> impl Iterator<Item = usize> {
    lines.iter().scan(first, |next, text| {
        Some(if text.kind == LineKind::Removed {
            *next
        } else {
            *next = text.no.saturating_add(1);
            text.no
        })
    })
}

/// The text is the file the hunk was read from.
fn agrees(hunk: &Hunk, source: &[String]) -> bool {
    hunk.lines
        .iter()
        .filter(|text| text.kind != LineKind::Removed)
        .all(|text| {
            text.no
                .checked_sub(1)
                .and_then(|at| source.get(at))
                .is_some_and(|line| line.trim_end_matches('\r') == text.text.trim_end_matches('\r'))
        })
}

/// Where the item holding the first change of `hunk` starts.
fn changed_item_start(hunk: &Hunk, start: usize, items: &[ItemSpan]) -> Option<usize> {
    let (at, _) = places(start, &hunk.lines)
        .zip(&hunk.lines)
        .find(|(_, text)| text.kind != LineKind::Context)?;
    items
        .iter()
        .filter(|item| !item.container)
        .filter(|item| (line(item.start)..=line(item.end)).contains(&at))
        .map(|item| line(item.start))
        .max()
}

fn context(source: &[String], lines: Range<usize>) -> impl Iterator<Item = DiffLine> {
    lines.filter_map(|no| {
        Some(DiffLine {
            no_newline: false,
            kind: LineKind::Context,
            text: source.get(no.checked_sub(1)?)?.clone(),
            no,
        })
    })
}

/// `file` with its hunks covering the whole new side, or `None` where `source` cannot be laid over it. Each hunk
/// keeps its place and header; one starts where the item of its first change does.
#[must_use]
pub(crate) fn pad(file: &FileDiff, source: &SourceNote) -> Option<(FileDiff, Own)> {
    let text = source.lines.as_slice();
    if file.binary
        || !matches!(file.status, FileStatus::Modified | FileStatus::Renamed)
        || file.hunks.is_empty()
        || !file.hunks.iter().all(|hunk| agrees(hunk, text))
    {
        return None;
    }
    let headers = file
        .hunks
        .iter()
        .map(|hunk| header(&hunk.header).filter(|found| found.old.1 > 0 && found.new.1 > 0))
        .collect::<Option<Vec<_>>>()?;
    let end_of = |found: &Header| found.new.0.saturating_add(found.new.1);
    let ends = std::iter::once(1).chain(headers.iter().map(end_of));
    let mut starts = file
        .hunks
        .iter()
        .zip(&headers)
        .zip(ends)
        .enumerate()
        .map(|(at, ((hunk, found), after))| {
            let own = found.new.0;
            if after > own {
                return None;
            }
            Some(if at == 0 {
                1
            } else {
                changed_item_start(hunk, own, &source.items)
                    .map_or(own, |start| start.clamp(after, own))
            })
        })
        .collect::<Option<Vec<_>>>()?;
    starts.push(text.len().saturating_add(1));
    let padded = file
        .hunks
        .iter()
        .zip(&headers)
        .zip(starts.windows(2))
        .map(|((hunk, found), bounds)| {
            let &[start, next] = bounds else {
                return None;
            };
            let lead = found.new.0.checked_sub(start)?;
            next.checked_sub(end_of(found))?;
            let lines = context(text, start..found.new.0)
                .chain(hunk.lines.iter().cloned())
                .chain(context(text, end_of(found)..next))
                .collect();
            let own = lead..lead.saturating_add(hunk.lines.len());
            // The header stays the diff's: risks and copied text are read from it.
            let header = hunk.header.clone();
            Some((Hunk { header, lines }, own))
        })
        .collect::<Option<Vec<_>>>()?;
    let (hunks, own) = padded.into_iter().unzip();
    let file = FileDiff {
        hunks,
        ..file.clone()
    };
    Some((file, own))
}

/// One line of a padded file while its mask is being decided.
struct Spot<'a> {
    at: usize,
    kind: LineKind,
    noisy: bool,
    text: &'a str,
    shown: &'a mut bool,
}

impl Spot<'_> {
    fn changed(&self) -> bool {
        self.kind != LineKind::Context
    }

    /// A removal standing at an item's first line was before it.
    fn inside(&self, lines: &RangeInclusive<usize>) -> bool {
        lines.contains(&self.at) && (self.kind != LineKind::Removed || self.at > *lines.start())
    }
}

fn indent(text: &str) -> usize {
    text.len().saturating_sub(text.trim_start().len())
}

/// A removed attribute or decorator right above what is left of the item at `span` was its own. A blank line or
/// closing brace outside its brackets ends it.
fn lost_attribute(spots: &[Spot<'_>], span: &RangeInclusive<usize>) -> bool {
    let above = spots
        .iter()
        .take_while(|spot| spot.at == *span.start() && spot.kind == LineKind::Removed)
        .count();
    spots
        .iter()
        .take(above)
        .rev()
        .scan(0_isize, |open, spot| {
            let outside = *open <= 0;
            for bracket in spot.text.chars() {
                match bracket {
                    ')' | ']' | '}' => *open = open.saturating_add(1),
                    '(' | '[' | '{' => *open = open.saturating_sub(1),
                    _ => {}
                }
            }
            Some((outside, spot))
        })
        .take_while(|(outside, spot)| !(*outside && matches!(spot.text.trim(), "" | "}")))
        .any(|(_, spot)| {
            let text = spot.text.trim_start();
            !spot.noisy && (text.starts_with("#[") || text.starts_with('@'))
        })
}

/// What was removed right below the item was its end when it sat deeper than the item's header line.
fn lost_tail(after: &[Spot<'_>], end: usize, header: usize) -> bool {
    after
        .iter()
        .take_while(|spot| spot.at == end.saturating_add(1) && spot.kind == LineKind::Removed)
        .find(|spot| !spot.text.trim().is_empty())
        .is_some_and(|spot| !spot.noisy && indent(spot.text) > header)
}

/// Whether the item at `span` holds a change to read. `spots` are its lines and `after` what follows them.
fn touched(
    spots: &[Spot<'_>],
    after: &[Spot<'_>],
    span: &RangeInclusive<usize>,
    header: usize,
) -> bool {
    let tail = spots
        .iter()
        .find(|spot| spot.at == header && spot.kind != LineKind::Removed)
        .is_some_and(|spot| lost_tail(after, *span.end(), indent(spot.text)));
    tail || lost_attribute(spots, span)
        || spots
            .iter()
            .any(|spot| spot.inside(span) && spot.changed() && !spot.noisy)
}

/// Items by where they start, outermost first.
fn ordered(items: &[ItemSpan]) -> Vec<ItemSpan> {
    let mut sorted = items.to_vec();
    sorted.sort_by_key(|item| (item.start, Reverse(item.end)));
    sorted
}

/// Turns `mask`, the context rule over the padded `file`, into the view by function. `noise` marks, per hunk and
/// line, the changes the analysis hides; `signatures` says which unchanged header lines are added.
pub(crate) fn fold(
    file: &FileDiff,
    mask: &mut [Vec<bool>],
    noise: &[Vec<bool>],
    items: &[ItemSpan],
    signatures: Signatures,
) {
    let lines = file.hunks.iter().flat_map(|hunk| &hunk.lines);
    let mut spots: Vec<Spot<'_>> = places(1, &lines.cloned().collect::<Vec<_>>())
        .zip(
            file.hunks
                .iter()
                .flat_map(|hunk| &hunk.lines)
                .zip(noise.iter().flatten())
                .zip(mask.iter_mut().flatten()),
        )
        .map(|(at, ((text, &noisy), shown))| Spot {
            at,
            kind: text.kind,
            noisy,
            text: &text.text,
            shown,
        })
        .collect();
    // Places never go back, so the lines of an item are one run.
    let within = |spots: &[Spot<'_>], lines: &RangeInclusive<usize>| {
        spots.partition_point(|spot| spot.at < *lines.start())
            ..spots.partition_point(|spot| spot.at <= *lines.end())
    };
    let mut folded_to = 0_usize;
    for item in ordered(items) {
        let span = line(item.start)..=line(item.end);
        // An item inside one already decided, such as a nested function, goes with it.
        if !item.container && *span.start() <= folded_to {
            continue;
        }
        let run = within(&spots, &span);
        let Some((head, after)) = spots.split_at_mut_checked(run.end) else {
            continue;
        };
        let Some(inside) = head.get_mut(run) else {
            continue;
        };
        let header = line(item.header);
        if item.container {
            let named = match signatures {
                Signatures::On => true,
                Signatures::Changed => touched(inside, after, &span, header),
                Signatures::Off => false,
            };
            for spot in inside.iter_mut().filter(|spot| !spot.changed()) {
                *spot.shown |= named && (spot.at == header || spot.at == *span.end());
            }
            continue;
        }
        folded_to = *span.end();
        let read = touched(inside, after, &span, header);
        let long = span.end().saturating_sub(*span.start()) >= ITEM_LIMIT;
        let named = match signatures {
            Signatures::On => true,
            Signatures::Changed => read,
            Signatures::Off => false,
        };
        for spot in inside.iter_mut().filter(|spot| spot.inside(&span)) {
            let hidden = spot.changed() && spot.noisy;
            match (read, long) {
                (true, false) => *spot.shown = !hidden,
                (true, true) => {}
                (false, _) => *spot.shown &= spot.changed(),
            }
            *spot.shown |= named && spot.at == header && spot.kind != LineKind::Removed && !hidden;
        }
    }
}

#[cfg(test)]
mod tests {
    use ob_diff::parse_diff;
    use ob_diffview::{Mode, Row, line_of};
    use ob_proto::gui::{BlockNote, FileNote, HideReason, HunkNote, Risk};
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::comments::Side;
    use crate::focus::FileFocus;
    use crate::risks::Risks;
    use crate::state::DiffState;

    fn source(lines: usize, items: &[(u32, u32)]) -> SourceNote {
        SourceNote {
            lines: (1..=lines).map(|no| format!("l{no}")).collect(),
            items: items
                .iter()
                .map(|&(start, end)| ItemSpan {
                    start,
                    header: start,
                    end,
                    container: false,
                })
                .collect(),
        }
    }

    fn file(diff: &str) -> FileDiff {
        let text = format!("diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n{diff}");
        parse_diff(&text).unwrap_or_default().remove(0)
    }

    #[test]
    fn hunks_grow_to_the_whole_file_and_split_at_the_item_of_the_next_change() {
        let diff = "@@ -2,1 +2,1 @@\n-old\n+l2\n@@ -8,1 +8,1 @@\n-old\n+l8\n";

        let (padded, own) = pad(&file(diff), &source(10, &[(1, 3), (6, 9)])).expect("pads");

        let got: Vec<(&str, usize)> = padded
            .hunks
            .iter()
            .map(|hunk| (hunk.header.as_str(), hunk.lines.len()))
            .collect();
        assert_eq!(
            (got, own),
            (
                vec![("@@ -2,1 +2,1 @@", 6), ("@@ -8,1 +8,1 @@", 6)],
                vec![1..3, 2..4]
            )
        );
    }

    /// Inline rows as words: a context or added line by its number, `G` a gap and its length.
    fn drawn(state: &DiffState) -> String {
        let rows = state.layout().window(0, state.layout().len());
        rows.iter()
            .filter_map(|row| match row {
                Row::File { .. } | Row::Hunk { .. } => None,
                Row::Context { id, line, .. } | Row::Added { id, line } => {
                    line_of(state.files(), *id, *line).map(|text| text.no.to_string())
                }
                Row::Removed { .. } => Some("-".to_owned()),
                Row::Gap { lines, .. } => Some(format!("G{lines}")),
                Row::Item { .. }
                | Row::Note { .. }
                | Row::Loose { .. }
                | Row::Thread { .. }
                | Row::Hidden { .. }
                | Row::Why { .. }
                | Row::Risk { .. }
                | Row::Pair { .. } => Some("?".to_owned()),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn focused(diff: &str, source: SourceNote, blocks: &[Option<HideReason>]) -> DiffState {
        let note = FileNote {
            path: "a.rs".to_owned(),
            hidden: false,
            reason: None,
            same_as: None,
            items: Vec::new(),
            text: Vec::new(),
            source: Some(source),
            hunks: vec![HunkNote {
                blocks: blocks
                    .iter()
                    .map(|&reason| BlockNote {
                        reason,
                        note: None,
                        key: None,
                        judged: None,
                    })
                    .collect(),
                item: None,
            }],
        };
        let mut state = DiffState::new(vec![file(diff)], Mode::Inline);
        state.set_focus(
            vec![Some(FileFocus {
                note,
                context: 1,
                relaxed_context: 3,
            })],
            80,
        );
        state
    }

    const ONE_LINE: &str = "@@ -9,3 +9,3 @@\n l9\n-old\n+l10\n l11\n";

    #[test]
    fn a_one_line_change_draws_its_whole_function_and_folds_the_others() {
        let state = focused(ONE_LINE, source(20, &[(1, 5), (7, 14), (16, 19)]), &[None]);

        assert_eq!(drawn(&state), "G6 7 8 9 - 10 11 12 13 14 G6");
    }

    #[test]
    fn a_removed_attribute_names_the_function_below_it_and_a_removed_brace_does_not() {
        let cases = [
            ("-#[must_use]\n", 3, "G3 4 - 5 6 7 8 G4"),
            ("-#[cfg_attr(\n-    test\n-)]\n", 5, "G3 4 - - - 5 6 7 8 G4"),
            (
                "-#[cfg_attr(\n-    test,\n-\n-    must_use\n-)]\n",
                7,
                "G3 4 - - - - - 5 6 7 8 G4",
            ),
            ("-}\n", 3, "G3 4 - G8"),
        ];
        for (removed, old, want) in cases {
            let diff = format!("@@ -4,{old} +4,2 @@\n l4\n{removed} l5\n");

            let state = focused(&diff, source(12, &[(1, 3), (5, 8)]), &[None]);

            assert_eq!(drawn(&state), want, "{removed}");
        }
    }

    #[test]
    fn a_removal_below_an_item_is_its_own_only_when_indented_under_its_header() {
        let cases = [("  gone", "G4 5 6 7 - 8 G4"), ("gone", "G7 - 8 G4")];
        for (removed, want) in cases {
            let diff = format!("@@ -7,2 +7,1 @@\n   l7\n-{removed}\n");
            let mut note = source(12, &[(5, 7)]);
            for line in note.lines.iter_mut().skip(5).take(2) {
                line.insert_str(0, "  ");
            }

            let state = focused(&diff, note, &[None]);

            assert_eq!(drawn(&state), want, "{removed}");
        }
    }

    #[test]
    fn signatures_pick_which_item_and_container_lines_are_added() {
        // an impl of two functions around line 10's change, then an unchanged impl
        let item = |start, end, container| ItemSpan {
            start,
            header: start,
            end,
            container,
        };
        let cases = [
            (Signatures::On, "G1 2 3 G4 8 9 - 10 11 G2 14 G1 16 G3 20"),
            (Signatures::Changed, "G1 2 G5 8 9 - 10 11 G2 14 G6"),
            (Signatures::Off, "G7 8 9 - 10 11 G9"),
        ];
        for (signatures, want) in cases {
            let mut note = source(20, &[]);
            note.items = vec![
                item(2, 14, true),
                item(3, 6, false),
                item(8, 11, false),
                item(16, 20, true),
            ];
            let mut state = focused(ONE_LINE, note, &[None]);

            state.set_signatures(signatures, 80);

            assert_eq!(drawn(&state), want, "{signatures:?}");
        }
    }

    #[test]
    fn a_function_whose_only_change_is_noise_stays_folded_and_says_why() {
        let mut state = focused(
            ONE_LINE,
            source(20, &[(7, 14)]),
            &[Some(HideReason::Comments)],
        );
        state.set_signatures(Signatures::On, 80);
        let why = state
            .layout()
            .window(0, state.layout().len())
            .iter()
            .find_map(|row| match *row {
                Row::Gap { id, from, lines } if from > 0 => state.gap_reason(id, from, lines),
                Row::File { .. }
                | Row::Item { .. }
                | Row::Note { .. }
                | Row::Loose { .. }
                | Row::Thread { .. }
                | Row::Hidden { .. }
                | Row::Why { .. }
                | Row::Risk { .. }
                | Row::Hunk { .. }
                | Row::Context { .. }
                | Row::Removed { .. }
                | Row::Added { .. }
                | Row::Gap { .. }
                | Row::Pair { .. } => None,
            });

        assert_eq!(
            (drawn(&state), why),
            (
                "G6 7 G14".to_owned(),
                Some("Only comments changed, no code")
            )
        );
    }

    #[test]
    fn a_very_long_function_keeps_context_lines_and_a_gap_opens_the_rest() {
        let diff = "@@ -100,3 +100,3 @@\n l100\n-old\n+l101\n l102\n";
        let mut state = focused(diff, source(300, &[(10, 290)]), &[None]);
        let folded = drawn(&state);
        state.pick_row(4, 80);
        assert!(state.open_gap(80));

        assert_eq!(folded, "G9 10 G89 100 - 101 102 G198");
        assert!(
            drawn(&state).starts_with("G9 10 11 12 "),
            "{}",
            drawn(&state)
        );
    }

    #[test]
    fn a_patch_is_the_diff_s_own_hunk_and_padding_has_none() {
        let mut state = focused(ONE_LINE, source(20, &[(7, 14), (16, 19)]), &[None]);
        let patches: Vec<Option<String>> = (0..state.layout().len())
            .map(|row| {
                state.pick_row(row, 80);
                state.cursor_hunk_patch()
            })
            .collect();
        let want = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -9,3 +9,3 @@\n l9\n-old\n+l10\n l11\n";

        let on: Vec<usize> = (0..patches.len())
            .filter(|&row| patches.get(row).is_some_and(Option::is_some))
            .collect();
        assert!(patches.iter().flatten().all(|patch| patch == want));
        // the header and the four rows of the hunk's own lines
        assert_eq!(on.len(), 5, "{on:?} in {}", drawn(&state));
    }

    #[test]
    fn a_comment_stays_on_its_line_when_the_padding_is_put_away() {
        let mut state = focused(ONE_LINE, source(20, &[(7, 14)]), &[None]);
        let on_line = |state: &DiffState| {
            let (row, _) = state.comment_rows().first().copied()?;
            match state.layout().row(row) {
                Some(Row::Context { id, line, .. }) => line_of(state.files(), *id, *line),
                _ => None,
            }
            .map(|text| text.text.clone())
        };
        // l13 is drawn only by the padding.
        let padding = (0..state.layout().len()).find(|&row| {
            state.pick_row(row, 80);
            state.cursor_target() == Some((0, Some(13)))
        });
        state.pick_row(padding.unwrap_or_default(), 80);
        let mut draft = state.draft_comment(Side::New).expect("a line");
        draft.body = "why".to_owned();
        state.save_comment(draft);
        let focused = on_line(&state);
        state.toggle_everything(80);

        assert_eq!(
            (focused.as_deref(), on_line(&state).as_deref()),
            (Some("l13"), Some("l13"))
        );
    }

    #[test]
    fn a_flagged_file_still_draws_its_whole_function() {
        let mut state = focused(ONE_LINE, source(20, &[(7, 14)]), &[None]);

        state.set_risks(
            Risks::new(vec![Risk {
                repo: String::new(),
                file: "a.rs".to_owned(),
                lines: Some((10, 10)),
                why: "w".to_owned(),
            }]),
            80,
        );

        assert!(
            drawn(&state).contains("7 8 9 - 10 11 12 13 14"),
            "{}",
            drawn(&state)
        );
    }

    #[test]
    fn the_cursor_keeps_its_line_when_a_refocus_drops_the_padding() {
        let mut state = focused(ONE_LINE, source(20, &[(7, 14)]), &[None]);
        let added = (0..state.layout().len())
            .find(|&row| matches!(state.layout().row(row), Some(Row::Added { .. })));
        state.pick_row(added.unwrap_or_default(), 80);
        let mut focus = state.focus().to_vec();
        if let Some(Some(focus)) = focus.first_mut() {
            focus.note.source = None;
        }

        state.set_focus(focus, 80);

        assert_eq!(state.cursor_target(), Some((0, Some(10))));
    }

    #[test]
    fn a_gap_opened_in_one_repo_leaves_the_same_path_in_another_folded() {
        let note = |state: &DiffState| state.focus().first().cloned().flatten();
        let one = focused(ONE_LINE, source(20, &[(1, 5), (7, 14)]), &[None]);
        let mut state = DiffState::new(vec![file(ONE_LINE), file(ONE_LINE)], Mode::Inline);
        state.set_focus(vec![note(&one), note(&one)], 80);
        let closed = drawn(&state);

        state.pick_row(2, 80);
        assert!(state.open_gap(80), "{closed}");

        let second = closed
            .split_at_checked(closed.len() / 2)
            .map(|(_, tail)| tail);
        assert!(second.is_some_and(|tail| drawn(&state).ends_with(tail)));
        assert!(drawn(&state).len() > closed.len());
    }

    #[test]
    fn a_text_that_is_not_the_diff_s_or_a_new_file_is_left_alone() {
        let stale = "@@ -2,1 +2,1 @@\n-old\n+other\n";
        let mut added = file("@@ -0,0 +1,1 @@\n+l1\n");
        added.status = FileStatus::Added;

        assert_eq!(
            (
                pad(&file(stale), &source(3, &[])),
                pad(&added, &source(1, &[]))
            ),
            (None, None)
        );
    }
}
