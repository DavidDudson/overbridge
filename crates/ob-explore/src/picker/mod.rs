//! The repo list drawn in the @explore tab (`renderPicker` and `pickerHit` in `src/explore.ts`).

use std::collections::HashSet;

use ob_termtext::{dim, fit, inverse};

/// Rows above and below the repo list.
const CHROME: usize = 4;

/// The legend row, as `legendOf(Keyset.explore, { enter: "open" })` words it.
const LEGEND: &str = " j/k move   g/G ends   ⏎ open   q quit";

/// What the list draws.
pub(crate) struct View<'a> {
    pub repos: &'a [String],
    pub selected: usize,
    /// Repos with a checkout already, marked in the list.
    pub checked_out: &'a HashSet<String>,
    /// The repo whose panel is open beside the list.
    pub open: Option<&'a str>,
    pub width: usize,
    pub height: usize,
    pub message: Option<&'a str>,
}

/// Rows the repo list gets in a picker `height` rows tall.
fn body(height: usize) -> usize {
    height.saturating_sub(CHROME).max(1)
}

/// The first repo shown, so the selected one stays inside a list `height` rows tall (chrome included).
pub(crate) fn offset(selected: usize, count: usize, height: usize) -> usize {
    let rows = body(height);

    selected
        .saturating_sub(rows / 2)
        .min(count.saturating_sub(rows))
}

/// The repo list: the registered repos that fit, the selected one inverted, the open one marked `▸`.
pub(crate) fn render(view: &View<'_>) -> Vec<String> {
    let first = offset(view.selected, view.repos.len(), view.height);
    let list = view
        .repos
        .iter()
        .enumerate()
        .skip(first)
        .take(body(view.height))
        .map(|(at, repo)| {
            let open = if view.open == Some(repo.as_str()) {
                "▸"
            } else {
                " "
            };
            let mark = if view.checked_out.contains(repo) {
                "●"
            } else {
                "○"
            };
            let line = fit(&format!("{open} {mark} {repo}"), view.width);

            if at == view.selected {
                inverse(&line)
            } else {
                line
            }
        });
    let empty = view.repos.is_empty().then(|| {
        fit(
            "  no repos registered; add one with `overbridge repo add <name> <url>`",
            view.width,
        )
    });
    let footer = view.message.map_or_else(
        || fit(&dim(LEGEND), view.width),
        |message| fit(message, view.width),
    );

    std::iter::once(fit(" Explore · default branches", view.width))
        .chain(std::iter::once(String::new()))
        .chain(empty)
        .chain(list)
        .chain(std::iter::once(String::new()))
        .chain(std::iter::once(footer))
        .collect()
}

/// The index of the repo at 0-based screen `row`, if that row shows one.
pub(crate) fn hit(row: usize, count: usize, selected: usize, height: usize) -> Option<usize> {
    let line = row.checked_sub(2)?;

    (line < body(height))
        .then(|| offset(selected, count, height).saturating_add(line))
        .filter(|at| *at < count)
}

#[cfg(test)]
mod tests;
