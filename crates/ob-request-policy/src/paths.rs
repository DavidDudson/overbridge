//! POSIX path text as Node's `path` module reads it: the policy compares strings, never the file system.

/// `path.basename`: the last segment, without trailing slashes.
pub(crate) fn basename(path: &str) -> &str {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default()
}

/// `path.normalize` of an absolute path: `.` and empty segments dropped, `..` popping one, none above the root.
fn normalize_absolute(path: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();

    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                kept.pop();
            }
            other => kept.push(other),
        }
    }

    format!("/{}", kept.join("/"))
}

/// `path.join(base, rel)` for an absolute `base`.
pub(crate) fn join(base: &str, rel: &str) -> String {
    if base.is_empty() {
        return normalize_relative(rel);
    }
    let joined = normalize_absolute(&format!("{base}/{rel}"));

    if base.starts_with('/') {
        joined
    } else {
        joined.trim_start_matches('/').to_owned()
    }
}

fn normalize_relative(path: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();

    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." if kept.last().is_some_and(|last| *last != "..") => {
                kept.pop();
            }
            other => kept.push(other),
        }
    }

    if kept.is_empty() {
        ".".to_owned()
    } else {
        kept.join("/")
    }
}

/// `path.resolve(cwd, path)` with an absolute `cwd`.
pub(crate) fn resolve(cwd: &str, path: &str) -> String {
    if path.starts_with('/') {
        normalize_absolute(path)
    } else {
        normalize_absolute(&format!("{cwd}/{path}"))
    }
}

/// Whether `path` is `dir` or inside it.
#[must_use]
pub fn within(path: &str, dir: &str) -> bool {
    path == dir
        || if dir.ends_with('/') {
            path.starts_with(dir)
        } else {
            path.strip_prefix(dir)
                .is_some_and(|rest| rest.starts_with('/'))
        }
}
