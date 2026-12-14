//! The glob subset that `generated` config uses: `*` (within a path segment), `**`, `?` and `{a,b}`.

/// True when `path` matches `pattern`.
pub(crate) fn matches(pattern: &str, path: &str) -> bool {
    expand(pattern).iter().any(|p| {
        match_here(
            &p.chars().collect::<Vec<_>>(),
            &path.chars().collect::<Vec<_>>(),
        )
    })
}

/// Brace alternatives expanded into plain patterns, `{a,b}c` becoming `ac` and `bc`.
fn expand(pattern: &str) -> Vec<String> {
    let Some(open) = pattern.find('{') else {
        return vec![pattern.to_owned()];
    };
    let Some(close) = pattern
        .get(open..)
        .and_then(|rest| rest.find('}'))
        .map(|c| open + c)
    else {
        return vec![pattern.to_owned()];
    };
    let (head, tail) = (
        pattern.get(..open).unwrap_or(""),
        pattern.get(close + 1..).unwrap_or(""),
    );
    let body = pattern.get(open + 1..close).unwrap_or("");

    body.split(',')
        .flat_map(|alt| expand(&format!("{head}{alt}{tail}")))
        .collect()
}

fn match_here(p: &[char], s: &[char]) -> bool {
    match p.split_first() {
        None => s.is_empty(),
        Some(('*', rest)) if rest.first() == Some(&'*') => {
            let after = rest.get(1..).unwrap_or(&[]);

            if let Some(after_slash) = after.strip_prefix(&['/']) {
                // `**/` matches any number of directories, none included
                (0..=s.len()).any(|i| {
                    (i == 0 || s.get(i - 1) == Some(&'/'))
                        && match_here(after_slash, s.get(i..).unwrap_or(&[]))
                })
            } else {
                (0..=s.len()).any(|i| match_here(after, s.get(i..).unwrap_or(&[])))
            }
        }
        Some(('*', rest)) => {
            let segment = s.iter().take_while(|c| **c != '/').count();

            (0..=segment).any(|i| match_here(rest, s.get(i..).unwrap_or(&[])))
        }
        Some(('?', rest)) => s
            .split_first()
            .is_some_and(|(c, tail)| *c != '/' && match_here(rest, tail)),
        Some((c, rest)) => s
            .split_first()
            .is_some_and(|(d, tail)| c == d && match_here(rest, tail)),
    }
}
