//! Folding one turn's usage into the totals: its tokens, its compaction notes, and the skills it ran.

use super::Folder;
use crate::record::{CompactionNote, Usage};
use crate::summary::{CompactionRow, SkillCost, add_tokens, context_of};

/// The note's sizes, and its trigger when the row has none yet.
fn fill_row(row: &mut CompactionRow, note: &CompactionNote) {
    row.before = note.before.or(row.before);
    row.after = note.after.or(row.after);
    if row.trigger.is_none() {
        row.trigger = note.trigger.clone().filter(|item| !item.is_empty());
    }
}

impl Folder<'_> {
    /// Fill the oldest unmeasured compaction row from a transcript note, and total its sizes.
    pub(super) fn measure_compaction(&mut self, note: &CompactionNote) {
        let found = self.compactions.get(self.measured_from..).and_then(|rest| {
            rest.iter()
                .position(|ch| ch.before.is_none() && ch.after.is_none())
        });
        if let Some(pos) = found {
            let idx = self.measured_from.saturating_add(pos);
            self.measured_from = idx.saturating_add(1);
            if let Some(row) = self.compactions.get_mut(idx) {
                fill_row(row, note);
            }
        }
        if let (Some(before), Some(after)) = (note.before, note.after) {
            self.totals.compaction.before_sum += before;
            self.totals.compaction.after_sum += after;
            self.totals.compaction.measured += 1.0;
        }
    }

    /// Add one turn's token usage to the totals.
    pub(super) fn add_usage_tokens(&mut self, user: &Usage) {
        let item = &mut self.totals.tokens;
        add_tokens(&mut item.totals, &user.tokens);
        item.turns += 1.0;
        item.context_sum += user.last_context;
        item.peak_context = item.peak_context.max(user.peak_context);
        item.sidechain_calls += user.sidechain_calls;
        for (meta, size) in user.models.iter() {
            *item.models.entry(meta, Default::default) += *size;
        }
    }
}

/// One turn's tokens and cost, shared over the `size` skills it ran.
pub(super) fn credit_skill(entry: &mut SkillCost, user: &Usage, cost: Option<f64>, size: f64) {
    entry.turns += 1.0;
    entry.tokens += (context_of(&user.tokens) + user.tokens.output) / size;
    entry.cache_tokens += (user.tokens.cache_create + user.tokens.cache_read) / size;
    entry.output += user.tokens.output / size;
    if let Some(cost) = cost {
        entry.usd += cost / size;
        entry.priced += 1.0;
    }
}
