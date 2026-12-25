use crate::Paths;

const ANY: [&str; 2] = ["*", "*/**/*"];
const ANY_DIRS: [&str; 2] = ["", "*/**/"];
const LEADING_DIRS: [&str; 2] = ["", "?*/**/"];

#[must_use]
pub fn config<S: AsRef<str>>(patterns: &[S]) -> Paths {
    let variants: Vec<String> = patterns
        .iter()
        .flat_map(|pattern| expand(pattern.as_ref()))
        .collect::<Vec<_>>()
        .iter()
        .flat_map(|part| config_variants(part))
        .filter(|variant| Paths::build(&[variant]).is_some())
        .collect();

    Paths::build(&variants).unwrap_or_default()
}

#[must_use]
pub fn bun(pattern: &str) -> Option<Paths> {
    if pattern.starts_with('!') || pattern.contains(['\\', '(', ')']) {
        return None;
    }

    Paths::build(&translate(pattern)?)
}

fn join<S: AsRef<str>>(heads: &[String], tails: &[S]) -> Vec<String> {
    heads
        .iter()
        .flat_map(|head| {
            tails.iter().map(move |tail| {
                let tail = tail.as_ref();
                let tail = match tail.strip_prefix('*') {
                    Some(rest) if head.ends_with('*') => rest,
                    Some(_) | None => tail,
                };

                format!("{head}{tail}")
            })
        })
        .collect()
}

fn literal(found: char) -> String {
    globset::escape(found.encode_utf8(&mut [0; 4]))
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

fn config_variants(part: &str) -> Vec<String> {
    let mut chars = part.chars().peekable();
    let mut out = vec![String::new()];

    while let Some(found) = chars.next() {
        out = match found {
            '*' if chars.next_if_eq(&'*').is_some() => {
                if chars.next_if_eq(&'/').is_some() {
                    join(&out, &ANY_DIRS)
                } else {
                    join(&out, &ANY)
                }
            }
            '*' => join(&out, &["*"]),
            '?' => join(&out, &["?"]),
            other => join(&out, &[literal(other)]),
        };
    }

    out
}

fn translate(pattern: &str) -> Option<Vec<String>> {
    let parts = split_top(pattern, '/');
    let last = parts.len().saturating_sub(1);
    let mut out = vec![String::new()];

    for (at, part) in parts.iter().enumerate() {
        if *part == "**" {
            let stars = match at {
                _ if at == last => &ANY,
                0 => &LEADING_DIRS,
                _ => &ANY_DIRS,
            };
            out = join(&out, stars);
            continue;
        }
        out = join(&out, &segment(part)?);

        if at != last {
            out = join(&out, &["/"]);
        }
    }

    Some(out)
}

fn class(set: &str) -> Vec<String> {
    let body = set.strip_prefix(['!', '^']);
    let negated = body.is_some();
    let body = body.unwrap_or(set);
    let slash = (negated != body.contains('/')).then(|| "/".to_owned());
    let one = match (body.is_empty(), negated) {
        (true, true) => Some("?".to_owned()),
        (true, false) => None,
        (false, _) => Some(format!("[{set}]")),
    };

    one.into_iter().chain(slash).collect()
}

fn split_top(text: &str, sep: char) -> Vec<&str> {
    let mut depth = 0_usize;
    let mut parts = Vec::new();
    let mut from = 0;

    for (at, found) in text.char_indices() {
        if found == '{' {
            depth = depth.saturating_add(1);
        } else if found == '}' {
            depth = depth.saturating_sub(1);
        } else if found == sep && depth == 0 {
            parts.push(text.get(from..at).unwrap_or_default());
            from = at.saturating_add(sep.len_utf8());
        }
    }
    parts.push(text.get(from..).unwrap_or_default());

    parts
}

fn segment(part: &str) -> Option<Vec<String>> {
    if part == "*" {
        return Some(vec!["?*".to_owned()]);
    }
    let mut chars = part.chars();
    let mut out = vec![String::new()];

    while let Some(found) = chars.next() {
        out = match found {
            '*' => join(&out, &["*"]),
            '?' => join(&out, &["?"]),
            '[' => {
                let (set, rest) = chars.as_str().split_once(']')?;
                chars = rest.chars();

                join(&out, &class(set))
            }
            '{' => {
                let (options, rest) = alternatives(chars.as_str())?;
                chars = rest.chars();
                join(&out, &options)
            }
            other => join(&out, &[literal(other)]),
        };
    }

    Some(out)
}

fn alternatives(text: &str) -> Option<(Vec<String>, &str)> {
    let mut depth = 0_usize;

    for (at, found) in text.char_indices() {
        match found {
            '{' => depth = depth.saturating_add(1),
            '}' if depth == 0 => {
                let options: Option<Vec<Vec<String>>> = split_top(text.get(..at)?, ',')
                    .into_iter()
                    .map(translate)
                    .collect();

                return Some((options?.concat(), text.get(at.saturating_add(1)..)?));
            }
            '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("a.ts", "src/a.ts", false)]
    #[case("*.ts", "src/a.ts", false)]
    #[case("src/*", "src/a/b", false)]
    #[case("src/**", "src/a/b", true)]
    #[case("src/**", "src", false)]
    #[case("**/*.snap", "a.snap", true)]
    #[case("**/*.snap", "x/y/a.snap", true)]
    #[case("a/**/b", "a/b", true)]
    #[case("a/**/b", "a/x/y/b", true)]
    #[case("a/**/b", "ab", false)]
    #[case("**", "a/b", true)]
    #[case("**.lock", "yarn.lock", true)]
    #[case("**.lock", "a/b/yarn.lock", true)]
    #[case("**.lock", "a/b/yarn.locks", false)]
    #[case("gen**", "gen/a/b", true)]
    #[case("gen**", "generated.rs", true)]
    #[case("src/a**z", "src/abz", true)]
    #[case("src/a**z", "src/a/b/z", true)]
    #[case("src/a**z", "src/az", true)]
    #[case("src/a**z", "other/az", false)]
    #[case("a?c", "abc", true)]
    #[case("a?c", "a/c", false)]
    #[case("a?c.ts", "aéc.ts", true)]
    #[case("a??c.ts", "aéc.ts", false)]
    #[case("é?.ts", "éü.ts", true)]
    #[case("é.ts", "è.ts", false)]
    #[case("*.{js,ts}", "a.ts", true)]
    #[case("*.{js,ts}", "a.rs", false)]
    #[case("{gen,dist}/**", "dist/a", true)]
    #[case("{**/a,b}", "x/a", true)]
    #[case("{**/a,b}", "b", true)]
    #[case("x{,.min}.js", "x.js", true)]
    #[case("[id].ts", "[id].ts", true)]
    #[case("[id].ts", "i.ts", false)]
    #[case("a{b", "a{b", true)]
    #[case("a}b", "a}b", true)]
    #[case("a\\b", "a\\b", true)]
    fn a_generated_config_glob(#[case] pattern: &str, #[case] path: &str, #[case] want: bool) {
        assert_eq!(config(&[pattern]).is_match(path), want);
    }

    #[rstest]
    #[case("[à-é].ts", "â.ts", true)]
    #[case("[à-é].ts", "é.ts", true)]
    #[case("[à-é].ts", "ü.ts", false)]
    #[case("[!à-é].ts", "â.ts", false)]
    fn a_persona_guard_range(#[case] pattern: &str, #[case] path: &str, #[case] want: bool) {
        assert_eq!(bun(pattern).expect("compiles").is_match(path), want);
    }
}
