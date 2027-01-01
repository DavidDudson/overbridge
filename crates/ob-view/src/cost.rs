//! CI and token totals of workspaces, read through ob-history's one calculation. The server's views word none of it.

use ob_shellview::Vocabulary;
use std::collections::BTreeSet;
use std::path::Path;

use ob_history::cost_total::{self, Figures, Pricing};
use ob_proto::gui::{CostBreakdown, CostTotals, Figure, WorkspaceCost};

fn wire(found: Figures) -> CostTotals {
    let figure = |value: Option<f64>| value.map(Figure::from);

    CostTotals {
        ci_usd: figure(found.ci_usd),
        token_usd: figure(found.token_usd),
        usd: figure(found.usd),
        ci_ms: figure(found.ci_ms),
        agent_ms: figure(found.agent_ms),
        ms: figure(found.ms),
        cost_partial: found.cost_partial,
        time_partial: found.time_partial,
        ci_unpriced: found.ci_unpriced,
        token_unpriced: found.token_unpriced,
    }
}

fn pricing(meta: &Path, vocabulary: Option<Vocabulary>) -> Pricing {
    meta.parent()
        .zip(vocabulary)
        .and_then(|(root, vocabulary)| {
            let file = root.join(ob_config::ROOT_CONFIG_FILE);
            ob_config::load_root_layers(&file, vocabulary).ok()
        })
        .map_or_default(|layers| Pricing::of(layers.to_json()))
}

/// The totals since `since` (epoch ms) of the workspaces in `names`, or of all without it. `None` when a history file
/// cannot be read, so nothing is shown as a figure it is not.
#[must_use]
pub fn breakdown(
    meta: &Path,
    names: Option<&BTreeSet<String>>,
    since: f64,
    vocabulary: Option<Vocabulary>,
) -> Option<CostBreakdown> {
    let found = cost_total::totals(meta, &pricing(meta, vocabulary), since, names).ok()?;

    Some(CostBreakdown {
        total: wire(found.total),
        rows: found
            .rows
            .into_iter()
            .map(|(ws, figures)| WorkspaceCost {
                ws,
                cost: wire(figures),
            })
            .collect(),
    })
}
