//! What the Repos screen says a repo has merged and not released.

use gpui::{Div, InteractiveElement as _, ParentElement as _, SharedString, Styled as _, div, px};
use ob_gui_api::control_ids::REPOS_RELEASE_PR;
use ob_gui_api::metrics::{space, text};
use ob_gui_api::{Theme, Token};
use ob_proto::gui::{Repo, RepoRelease, Unreleased};

use crate::click_log::Press as _;
use crate::controls::clickable::Clickable as _;
use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::status_bar;

/// Such as `v1.4.0`; unread and never released are told apart.
pub(crate) fn latest_words(release: &RepoRelease) -> String {
    match (&release.latest, &release.pending) {
        (Some(latest), _) => latest.clone(),
        (None, Some(_)) => "No release yet".to_owned(),
        (None, None) => "Release not known".to_owned(),
    }
}

/// Only a read that found nothing waiting says everything is out.
pub(crate) fn out_words(release: &RepoRelease) -> String {
    match release.pending.as_ref().map(Vec::len) {
        None => "Merged not out: not known".to_owned(),
        Some(0) if !release.more => "Everything is out".to_owned(),
        Some(count) if release.more => format!("{count}+ not out"),
        Some(count) => format!("{count} not out"),
    }
}

pub(crate) fn oldest_words(release: &RepoRelease, now: u64) -> Option<String> {
    let oldest = release
        .pending
        .iter()
        .flatten()
        .map(|merge| merge.at)
        .min()?;

    Some(format!("oldest {}", status_bar::since(oldest, now)))
}

/// Such as `v1.4.0 · 2 not out · oldest 3d ago`.
pub(crate) fn row_words(release: &RepoRelease, now: u64) -> String {
    [
        Some(latest_words(release)),
        Some(out_words(release)),
        oldest_words(release, now),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" \u{b7} ")
}

/// Such as `ENG-7 · feat: add it · #3 · sam · 2d ago`.
fn merge_words(repo: Option<&str>, merge: &Unreleased, now: u64) -> String {
    [
        merge.ticket.clone(),
        repo.map(str::to_owned),
        Some(merge.title.clone()),
        Some(format!("#{}", merge.pr)),
        merge.by.clone(),
        Some(status_bar::since(merge.at, now)),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" \u{b7} ")
}

fn merge_row(id: String, words: String, merge: &Unreleased, theme: &Theme) -> Div {
    let selector = id.clone();
    let url = merge.url.clone();

    div().w_full().debug_selector(move || selector).child(
        div()
            .flex()
            .gap(px(f32::from(space::S8)))
            .px(px(f32::from(space::S12)))
            .py(px(f32::from(space::S4)))
            .child(div().min_w_0().truncate().child(words))
            .children(merge.stale.then(|| {
                div()
                    .flex_none()
                    .text_color(paint(theme, Some(Token::StatusAttention)))
                    .child("Stale")
            }))
            .id(SharedString::from(id))
            .clickable(theme)
            .on_press(REPOS_RELEASE_PR, move |_, _, cx| cx.open_url(&url)),
    )
}

fn heading(words: String, theme: &Theme) -> Div {
    div()
        .px(px(f32::from(space::S12)))
        .pt(px(f32::from(space::S8)))
        .text_color(paint(theme, Some(Token::InkBright)))
        .child(words)
        .typeset(text::LABEL_STRONG)
}

/// Every repo's waiting merges, oldest first.
pub(crate) fn waiting(repos: &[Repo], now: u64, theme: &Theme) -> Vec<Div> {
    let mut rows: Vec<(&str, &Unreleased)> = repos
        .iter()
        .flat_map(|row| {
            let pending = row
                .release
                .iter()
                .filter_map(|release| release.pending.as_ref());
            pending.flatten().map(|merge| (row.repo.as_str(), merge))
        })
        .collect();
    rows.sort_by_key(|(_, merge)| merge.at);

    let title = (!rows.is_empty()).then(|| heading("Merged, not released".to_owned(), theme));

    title
        .into_iter()
        .chain(rows.into_iter().map(|(repo, merge)| {
            merge_row(
                format!("repos-waiting-{repo}-{}", merge.pr),
                merge_words(Some(repo), merge, now),
                merge,
                theme,
            )
        }))
        .collect()
}

/// A repo page's two groups: what waits for the next release, and what the latest one held.
pub(crate) fn grouped(row: &Repo, now: u64, theme: &Theme) -> Vec<Div> {
    let Some(release) = &row.release else {
        return Vec::new();
    };
    let rows_of = |merges: &[Unreleased], prefix| {
        merges
            .iter()
            .map(|merge| {
                let id = format!("{prefix}-{}-{}", row.repo, merge.pr);

                merge_row(id, merge_words(None, merge, now), merge, theme)
            })
            .collect::<Vec<_>>()
    };
    let next = heading(format!("Next release \u{b7} {}", out_words(release)), theme);
    let last =
        (!release.last.is_empty()).then(|| heading(format!("In {}", latest_words(release)), theme));

    std::iter::once(next)
        .chain(rows_of(
            release.pending.as_deref().unwrap_or_default(),
            "repos-next",
        ))
        .chain(last)
        .chain(rows_of(&release.last, "repos-last"))
        .collect()
}

#[cfg(test)]
mod tests {
    use ob_proto::gui::{RepoRelease, Unreleased};
    use pretty_assertions::assert_eq;

    use super::{latest_words, out_words};

    fn merge() -> Unreleased {
        Unreleased {
            pr: 1,
            title: String::new(),
            url: String::new(),
            ticket: None,
            by: None,
            at: 0,
            stale: false,
        }
    }

    #[test]
    fn only_a_read_with_nothing_waiting_says_all_is_out() {
        let cases = [
            (
                None,
                false,
                "Merged not out: not known",
                "Release not known",
            ),
            (Some(0), false, "Everything is out", "No release yet"),
            (Some(2), false, "2 not out", "No release yet"),
            (Some(0), true, "0+ not out", "No release yet"),
        ];

        for (pending, more, out, latest) in cases {
            let release = RepoRelease {
                pending: pending.map(|count| std::iter::repeat_with(merge).take(count).collect()),
                more,
                ..RepoRelease::default()
            };

            assert_eq!(
                (
                    out_words(&release).as_str(),
                    latest_words(&release).as_str()
                ),
                (out, latest)
            );
        }
    }
}
