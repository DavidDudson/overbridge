//! The file-link section of an agent's brief (`src/file-links.ts`, `src/ide.ts`).

use serde_json::Value as Json;

/// A commit-pinned GitHub permalink to one line.
const GITHUB_LINK: &str = "https://github.com/{owner}/{repo}/blob/{sha}/{relpath}#L{line}";

/// The resolved `ide` key: `ide: zed` or `ide: { name, link?, github? }`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ide {
    link: Option<String>,
    github: bool,
}

impl Ide {
    /// The config a bare ide name resolves to: its default link, and the GitHub link on. None for a name that is no editor.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        let link = match name {
            "zed" => Some("zed://file{path}:{line}"),
            "vscode" => Some("vscode://file{path}:{line}"),
            "webstorm" => Some("webstorm://open?file={path}&line={line}"),
            "none" => None,
            _ => return None,
        };

        Some(Self {
            link: link.map(str::to_owned),
            github: true,
        })
    }

    /// The `ide` of a resolved config: its `link` and whether the GitHub link follows (default true).
    #[must_use]
    pub fn from_config(ide: &Json) -> Option<Self> {
        ide.get("name").and_then(Json::as_str)?;

        Some(Self {
            link: ide.get("link").and_then(Json::as_str).map(str::to_owned),
            github: ide.get("github").and_then(Json::as_bool).unwrap_or(true),
        })
    }

    /// `$OVERBRIDGE_IDE` when it names a known ide.
    #[must_use]
    pub fn from_env(value: Option<&str>) -> Option<Self> {
        Self::named(value?.trim())
    }
}

fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = template.to_owned();

    for (key, value) in values {
        out = out.replace(&format!("{{{key}}}"), value);
    }

    out
}

/// The brief's "File references" section: how an agent writes a `file:line` reference as a markdown link. Empty when `ide` is unset, or
/// has neither an editor link nor the GitHub link.
#[must_use]
pub fn file_link_section(ide: Option<&Ide>) -> String {
    let Some(ide) = ide else {
        return String::new();
    };

    if ide.link.is_none() && !ide.github {
        return String::new();
    }

    let example = [
        ("path", "/abs/path/to/repo/AGENTS.md"),
        ("relpath", "AGENTS.md"),
        ("line", "268"),
        ("owner", "<owner>"),
        ("repo", "<repo>"),
        ("sha", "<sha>"),
    ];
    let main = ide.link.as_deref().unwrap_or(GITHUB_LINK);
    let arrow = ide.link.is_some() && ide.github;
    let uses_github = main == GITHUB_LINK
        || arrow
        || ["{owner}", "{repo}", "{sha}"]
            .iter()
            .any(|placeholder| main.contains(placeholder));
    let tail = if arrow {
        format!(" [↗]({})", fill(GITHUB_LINK, &example))
    } else {
        String::new()
    };
    let mut lines = vec![
        String::new(),
        "## File references".to_owned(),
        String::new(),
        "Write every file reference in your replies, plans and summaries as a markdown link the user can click, never as".to_owned(),
        "bare text. Give a line whenever the point is a spot in the file: label it `<file>:<line>`, or `<file>:<start>-<end>`".to_owned(),
        "for a range. A bare `<file>` label is only for the file as a whole (its links then use line 1). In a link target,".to_owned(),
        "write a space as `%20` and parentheses as `%28` and `%29`, so the link does not break. Like this:".to_owned(),
        String::new(),
        format!("[AGENTS.md:268]({}){tail}", fill(main, &example)),
        String::new(),
        format!(
            "- {}: `{main}`.",
            if ide.link.is_none() { "Link" } else { "Editor link" }
        ),
    ];

    if arrow {
        lines.push(format!(
            "- After it, a space and `[↗]({GITHUB_LINK})`, which opens the line on GitHub."
        ));
    }
    lines.push("- `{path}` is the absolute path, never a relative one. `{relpath}` is the path from the repo root. `{line}` is the line number.".to_owned());
    lines.push(format!(
        "  For a range, `{{line}}` is its first line{}.",
        if uses_github {
            ", and the GitHub link ends `#L<start>-L<end>`"
        } else {
            ""
        }
    ));

    if uses_github {
        lines.push("- `{owner}` and `{repo}` come from `git remote get-url origin`. `{sha}` is `git rev-parse HEAD` in that repo, so the link".to_owned());
        lines.push("  stays on the commit you read. It resolves on GitHub only once that commit is pushed. For a file outside a".to_owned());
        lines.push(
            "  GitHub repo, use its absolute path as the label and leave the GitHub link out."
                .to_owned(),
        );
    }

    let mut text = lines.join("\n");
    text.push('\n');

    text
}
