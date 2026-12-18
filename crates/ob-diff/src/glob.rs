//! The glob subset that `generated` config uses: `*` (within a path segment), `**`, `?` and `{a,b}`.

/// True when `path` matches `pattern`.
pub(crate) fn matches(pattern: &str, path: &str) -> bool {
    expand(pattern).iter().any(|part| {
        match_here(
            &part.chars().collect::<Vec<_>>(),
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
        .map(|ch| open.saturating_add(ch))
    else {
        return vec![pattern.to_owned()];
    };
    let (head, tail) = (
        pattern.get(..open).unwrap_or(""),
        pattern.get(close.saturating_add(1)..).unwrap_or(""),
    );
    let body = pattern.get(open.saturating_add(1)..close).unwrap_or("");

    body.split(',')
        .flat_map(|alt| expand(&format!("{head}{alt}{tail}")))
        .collect()
}

fn match_here(path: &[char], text: &[char]) -> bool {
    match path.split_first() {
        None => text.is_empty(),
        Some(('*', rest)) if rest.first() == Some(&'*') => {
            let after = rest.get(1..).unwrap_or(&[]);

            after.strip_prefix(&['/']).map_or_else(
                || (0..=text.len()).any(|idx| match_here(after, text.get(idx..).unwrap_or(&[]))),
                |after_slash| {
                    // `**/` matches any number of directories, none included
                    (0..=text.len()).any(|idx| {
                        (idx == 0
                            || idx.checked_sub(1).and_then(|prev| text.get(prev)) == Some(&'/'))
                            && match_here(after_slash, text.get(idx..).unwrap_or(&[]))
                    })
                },
            )
        }
        Some(('*', rest)) => {
            let segment = text.iter().take_while(|ch| **ch != '/').count();

            (0..=segment).any(|idx| match_here(rest, text.get(idx..).unwrap_or(&[])))
        }
        Some(('?', rest)) => text
            .split_first()
            .is_some_and(|(ch, tail)| *ch != '/' && match_here(rest, tail)),
        Some((ch, rest)) => text
            .split_first()
            .is_some_and(|(dir, tail)| ch == dir && match_here(rest, tail)),
    }
}
