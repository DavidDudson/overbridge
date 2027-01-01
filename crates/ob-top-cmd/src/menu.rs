use std::collections::BTreeMap;

use crate::model::{AppStatus, Custom, Ide, Link, Snapshot};

/// What a key of the menu does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Press {
    Open(String),
    /// Index into the snapshot's apps.
    Start(usize),
    Stop(usize),
}

const PR_KEYS: [char; 4] = ['p', 'u', 'w', 'c'];

/// `i` for the claimed work item, then `p` `u` `w` `c` for PRs and `i` for a plain link.
struct LinkKeys {
    prs: std::slice::Iter<'static, char>,
    issue: Option<char>,
    claimed: Option<usize>,
}

impl LinkKeys {
    fn new(snap: &Snapshot) -> Self {
        Self {
            prs: PR_KEYS.iter(),
            issue: Some('i'),
            claimed: snap.links.iter().rposition(|link| link.item.is_some()),
        }
    }

    fn next(&mut self, link: &Link, index: usize) -> Option<char> {
        if link.item.is_some() {
            return if self.claimed == Some(index) {
                self.issue.take()
            } else {
                None
            };
        }

        if link.status.is_some() || link.label.contains('#') {
            self.prs.next().copied()
        } else {
            self.issue.take()
        }
    }
}

/// The links under their keys, then the apps that `when:` does not rule out under `1` to `9`: a running one stops,
/// any other starts.
#[must_use]
pub fn presses(snap: &Snapshot) -> Vec<(char, Press)> {
    let mut keys = LinkKeys::new(snap);
    let links = snap.links.iter().enumerate().filter_map(|(index, link)| {
        keys.next(link, index)
            .map(|key| (key, Press::Open(link.url.clone())))
    });
    let apps = snap
        .apps
        .iter()
        .enumerate()
        .filter(|(_, app)| app.available)
        .zip('1'..='9')
        .map(|((at, app), key)| {
            let live = matches!(app.status, AppStatus::Running | AppStatus::Starting);

            (
                key,
                if live {
                    Press::Stop(at)
                } else {
                    Press::Start(at)
                },
            )
        });

    links.chain(apps).collect()
}

/// Named by repo when the workspace holds several.
#[must_use]
pub fn custom_labels(snap: &Snapshot) -> Vec<(&Custom, String)> {
    let mut repos: Vec<&str> = snap.custom.iter().map(|item| item.repo.as_str()).collect();
    repos.sort_unstable();
    repos.dedup();

    snap.custom
        .iter()
        .map(|custom| (custom, custom_label(custom, repos.len() > 1)))
        .collect()
}

fn custom_label(custom: &Custom, named: bool) -> String {
    let name = if named {
        format!("{} {}", custom.repo, custom.label)
    } else {
        custom.label.clone()
    };
    match custom.text.as_deref() {
        Some(text) if !text.is_empty() => format!("{name}: {text}"),
        Some(_) | None => name,
    }
}

const fn ide_command(ide: Ide) -> (&'static str, &'static str) {
    match ide {
        Ide::Vscode => ("vscode", "code"),
        Ide::Zed => ("zed", "zed"),
        Ide::Webstorm => ("webstorm", "webstorm"),
    }
}

/// The command of the repo's IDE, else of `editor`, which is like `code -w` or `zed`.
#[must_use]
pub fn editor_command(snap: &Snapshot) -> Option<Vec<String>> {
    ide_or_editor(snap.ide, snap.editor.as_deref())
}

/// The command of the configured IDE, else of the one the environment names.
#[must_use]
pub fn ide_or_editor(ide: Option<Ide>, editor: Option<&str>) -> Option<Vec<String>> {
    let command = |ide| vec![ide_command(ide).1.to_owned()];

    if let Some(ide) = ide {
        return Some(command(ide));
    }
    let words: Vec<String> = editor?.split_whitespace().map(str::to_owned).collect();

    match words.as_slice() {
        [] => None,
        [only] if only == "none" => None,
        [only] => Some(
            [Ide::Vscode, Ide::Zed, Ide::Webstorm]
                .into_iter()
                .find(|ide| ide_command(*ide).0 == only)
                .map_or_else(|| words.clone(), command),
        ),
        _ => Some(words),
    }
}

// `encodeURIComponent`: all but letters, digits and `-_.!~*'()` is percent-encoded as UTF-8
fn encode_component(text: &str) -> String {
    let mut out = String::new();

    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.extend(
                [byte >> 4, byte & 0x0f]
                    .into_iter()
                    .filter_map(|nibble| char::from_digit(u32::from(nibble), 16))
                    .map(|digit| digit.to_ascii_uppercase()),
            );
        }
    }

    out
}

/// Fills `{ws}`, `{repo}`, `{branch}`, `{pr}` and `{item}`, each URL-encoded.
#[must_use]
pub fn button_url(template: &str, env: &BTreeMap<String, String>) -> String {
    let mut out = template.to_owned();

    for (name, var) in [
        ("ws", "OVERBRIDGE_NAME"),
        ("repo", "OVERBRIDGE_REPO"),
        ("branch", "OVERBRIDGE_BRANCH"),
        ("pr", "OVERBRIDGE_PR"),
        ("item", "OVERBRIDGE_ITEM"),
    ] {
        let value = env.get(var).map_or("", String::as_str);
        out = out.replace(&format!("{{{name}}}"), &encode_component(value));
    }

    out
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_button_url_is_filled_with_encoded_values() {
        let env = BTreeMap::from([
            ("OVERBRIDGE_BRANCH".to_owned(), "feat/a b".to_owned()),
            ("OVERBRIDGE_PR".to_owned(), "7".to_owned()),
        ]);

        assert_eq!(
            button_url("https://ci.test/{branch}?pr={pr}&ws={ws}", &env),
            "https://ci.test/feat%2Fa%20b?pr=7&ws="
        );
    }
}
