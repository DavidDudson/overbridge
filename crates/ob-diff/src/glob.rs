//! The glob subset that `generated` config uses: `*` (within a path segment), `**`, `?` and `{a,b}`.

pub(crate) fn matches(pattern: &str, path: &str) -> bool {
    expand(pattern).iter().any(|part| {
        match_here(
            &part.chars().collect::<Vec<_>>(),
            &path.chars().collect::<Vec<_>>(),
        )
    })
}

fn expand(pattern: &str) -> Vec<String> {
    let Some(open) = pattern.find('{') else {
        return vec![pattern.to_owned()];
    };
    let body_at = open.saturating_add(1);
    let mut depth = 0_usize;
    let mut start = body_at;
    let mut alts = Vec::new();

    for (at, ch) in pattern.char_indices().skip_while(|(at, _)| *at < body_at) {
        match ch {
            '{' => depth = depth.saturating_add(1),
            ',' if depth == 0 => {
                alts.push(pattern.get(start..at).unwrap_or(""));
                start = at.saturating_add(1);
            }
            '}' if depth == 0 => {
                alts.push(pattern.get(start..at).unwrap_or(""));
                let head = pattern.get(..open).unwrap_or("");
                let tail = pattern.get(at.saturating_add(1)..).unwrap_or("");

                return alts
                    .iter()
                    .flat_map(|alt| expand(&format!("{head}{alt}{tail}")))
                    .collect();
            }
            '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }

    vec![pattern.to_owned()]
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

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn globs_match_config_patterns() {
        let cases = [
            ("a.ts", "a.ts", true),
            ("a.ts", "src/a.ts", false),
            ("*.ts", "a.ts", true),
            ("*.ts", "src/a.ts", false),
            ("src/*", "src/a", true),
            ("src/*", "src/a/b", false),
            ("src/**", "src/a/b", true),
            ("src/**", "src", false),
            ("**/*.snap", "a.snap", true),
            ("**/*.snap", "x/y/a.snap", true),
            ("a/**/b", "a/b", true),
            ("a/**/b", "a/x/y/b", true),
            ("a/**/b", "ab", false),
            ("**", "a/b", true),
            ("**.lock", "yarn.lock", true),
            ("**.lock", "a/b/yarn.lock", true),
            ("**.lock", "a/b/yarn.locks", false),
            ("gen**", "gen/a/b", true),
            ("gen**", "generated.rs", true),
            ("src/a**z", "src/abz", true),
            ("src/a**z", "src/a/b/z", true),
            ("src/a**z", "src/az", true),
            ("src/a**z", "other/az", false),
            ("a?c", "abc", true),
            ("a?c", "a/c", false),
            ("*.{js,ts}", "a.ts", true),
            ("*.{js,ts}", "a.rs", false),
            ("{gen,dist}/**", "dist/a", true),
            ("{**/a,b}", "x/a", true),
            ("{**/a,b}", "b", true),
            ("x{,.min}.js", "x.js", true),
            ("[id].ts", "[id].ts", true),
            ("[id].ts", "i.ts", false),
            ("a{b", "a{b", true),
            ("a}b", "a}b", true),
            ("a\\b", "a\\b", true),
        ];
        let wrong: Vec<_> = cases
            .iter()
            .filter(|(pattern, path, want)| matches(pattern, path) != *want)
            .collect();

        assert_eq!(wrong, Vec::<&(&str, &str, bool)>::new());
    }
}
