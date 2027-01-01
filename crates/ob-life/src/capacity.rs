//! How full the machine is against `max-workspaces`: a start over the ideal warns, and armadas hold there.
//!
//! The permission prompt over the max is the guard's (`ob_guard::capacity`).

use ob_fs::capacity::{Limit, Setting, active, limit};

use crate::Ctx;
use crate::opening::log;

/// The active workspaces and the limit for work in `repos`; `None` when the limit is off.
pub(crate) fn load(ctx: &Ctx<'_>, repos: &[&str]) -> Option<(u64, Limit)> {
    let root = &ctx.env.root;
    let meta = ctx.env.meta();
    let setting = ob_cli::load_root_layers(&root.join("config.yml"), ctx.env.vocabulary)
        .map_or(Setting::Dynamic, |layers| Setting::of(layers.to_json()));

    if setting == Setting::Dynamic {
        // a failed refresh leaves the last snapshot, or the cold start, in force
        drop(ob_history::capacity::refresh(
            &meta,
            ob_fs::f64_from_u64(ctx.now_ms),
        ));
    }
    let limit = limit(&meta, setting, repos)?;
    let busy = active(root, &meta, ctx.now_ms).len();

    Some((u64::try_from(busy).unwrap_or(u64::MAX), limit))
}

/// Says so when the workspace just opened takes the machine past the ideal.
pub(crate) fn warn(ctx: &mut Ctx<'_>, repos: &[String]) {
    let repos: Vec<&str> = repos.iter().map(String::as_str).collect();

    if let Some(text) = load(ctx, &repos).and_then(|(busy, limit)| over(busy, limit)) {
        log(ctx, &text);
    }
}

fn over(busy: u64, limit: Limit) -> Option<String> {
    (busy > limit.ideal).then(|| {
        format!(
            "warning: {busy} workspaces are active. This machine runs them well up to {} (max {}); see overbridge history --by capacity",
            limit.ideal, limit.max
        )
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::{Limit, over};

    #[rstest]
    #[case::at_the_ideal(10, false)]
    #[case::past_the_ideal(11, true)]
    fn warns_only_past_the_ideal(#[case] busy: u64, #[case] warns: bool) {
        assert_eq!(over(busy, Limit { ideal: 10, max: 13 }).is_some(), warns);
    }
}
