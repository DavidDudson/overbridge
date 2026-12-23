//! The Markdown of the screenshots artifact, and where it goes in a PR body.

const MARKER: &str = "<!-- screenshots -->";
const START: &str = "<!-- screenshots:start -->";
const END: &str = "<!-- screenshots:end -->";

/// One changed view; `before` is absent for a new one. Both are file paths.
#[derive(Debug)]
pub(super) struct Shot {
    pub label: String,
    pub before: Option<String>,
    pub after: String,
}

/// A before/after table for the changed views, then each new view under its label.
pub(super) fn markdown(shots: &[Shot]) -> String {
    let rows: Vec<String> = shots
        .iter()
        .filter_map(|shot| {
            let (label, before, after) = (&shot.label, shot.before.as_ref()?, &shot.after);

            Some(format!(
                "| {label} | ![{label} before]({before}) | ![{label} after]({after}) |"
            ))
        })
        .collect();
    let table = (!rows.is_empty())
        .then(|| format!("| | Before | After |\n|---|---|---|\n{}", rows.join("\n")));
    let singles = shots
        .iter()
        .filter(|shot| shot.before.is_none())
        .map(|shot| {
            let (label, after) = (&shot.label, &shot.after);

            format!("**{label}**\n\n![{label}]({after})")
        });

    table
        .into_iter()
        .chain(singles)
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// `body` with the images in it: over an earlier run's block, else at the template's marker, else at the end.
pub(super) fn spliced(body: &str, images: &str, url: &str) -> String {
    let block = format!(
        "{START}\n{}\n\n[Screenshots artifact]({url})\n{END}",
        images.trim()
    );
    let earlier = body.split_once(START).and_then(|(head, rest)| {
        let (_, tail) = rest.split_once(END)?;

        Some(format!("{head}{block}{tail}"))
    });

    earlier.unwrap_or_else(|| {
        if body.contains(MARKER) {
            body.replacen(MARKER, &block, 1)
        } else if body.is_empty() {
            block
        } else {
            format!("{body}\n\n{block}")
        }
    })
}
