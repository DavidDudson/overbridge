//! POSIX path text the way Node's `path` gives it: `normalize`, `join`, `resolve`, `dirname`, `basename`. Pure string work, no file system.

/// `path.posix.normalize`.
pub(crate) fn normalize(path: &str) -> String {
    if path.is_empty() {
        return ".".to_owned();
    }

    let absolute = path.starts_with('/');
    let trailing = path.ends_with('/');
    let mut parts: Vec<&str> = Vec::new();

    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|last| *last != "..") {
                    parts.pop();
                } else if !absolute {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }

    let body = parts.join("/");

    if body.is_empty() {
        return if absolute {
            "/".to_owned()
        } else if trailing {
            "./".to_owned()
        } else {
            ".".to_owned()
        };
    }

    let tail = if trailing { "/" } else { "" };

    if absolute {
        format!("/{body}{tail}")
    } else {
        format!("{body}{tail}")
    }
}

/// `path.posix.join(...parts)`: the non-empty parts joined with `/` and normalised; `.` when none.
pub(crate) fn join(parts: &[&str]) -> String {
    let joined: Vec<&str> = parts
        .iter()
        .copied()
        .filter(|part| !part.is_empty())
        .collect();

    if joined.is_empty() {
        ".".to_owned()
    } else {
        normalize(&joined.join("/"))
    }
}

/// `path.resolve(cwd, path)` for an absolute `cwd`: no trailing slash, `/` for the root.
pub(crate) fn resolve(cwd: &str, path: &str) -> String {
    let full = if path.starts_with('/') {
        normalize(path)
    } else {
        normalize(&format!("{cwd}/{path}"))
    };

    if full.len() > 1 {
        full.trim_end_matches('/').to_owned()
    } else {
        full
    }
}

/// `path.posix.dirname` of a normalised path.
pub(crate) fn dirname(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');

    if trimmed.is_empty() && path.starts_with('/') {
        return "/".to_owned();
    }

    match trimmed.rfind('/') {
        None => ".".to_owned(),
        Some(0) => "/".to_owned(),
        Some(index) => trimmed
            .get(..index)
            .unwrap_or("/")
            .trim_end_matches('/')
            .to_owned(),
    }
}

/// `path.posix.basename`.
pub(crate) fn basename(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');

    trimmed
        .rfind('/')
        .map_or(trimmed, |index| {
            trimmed.get(index.saturating_add(1)..).unwrap_or("")
        })
        .to_owned()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("", ".")]
    #[case("a//b/./c/", "a/b/c/")]
    #[case("/a/../..", "/")]
    #[case("../a/..", "..")]
    #[case("a/..", ".")]
    #[case("./", "./")]
    fn normalizes(#[case] input: &str, #[case] want: &str) {
        assert_eq!(normalize(input), want);
    }

    #[rstest]
    #[case(&["", "a"], "a")]
    #[case(&["/w/ws", "../repo/x"], "/w/repo/x")]
    #[case(&["", ""], ".")]
    fn joins(#[case] parts: &[&str], #[case] want: &str) {
        assert_eq!(join(parts), want);
    }

    #[rstest]
    #[case("/w/ws", "src/../x/", "/w/ws/x")]
    #[case("/w/ws", "/a/b/", "/a/b")]
    #[case("/w/ws", "/..", "/")]
    fn resolves(#[case] cwd: &str, #[case] path: &str, #[case] want: &str) {
        assert_eq!(resolve(cwd, path), want);
    }

    #[rstest]
    #[case("/a/b", "/a", "b")]
    #[case("/a", "/", "a")]
    #[case("/", "/", "")]
    #[case("a", ".", "a")]
    fn splits(#[case] path: &str, #[case] dir: &str, #[case] base: &str) {
        assert_eq!(dirname(path), dir);
        assert_eq!(basename(path), base);
    }
}
