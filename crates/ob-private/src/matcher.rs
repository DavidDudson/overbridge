//! The pure matcher: text and terms in, findings out.

use regress::{Flags, Regex};

/// What to look for. Terms match whole, patterns as written; both ignore ASCII case.
#[derive(Debug, Default)]
pub struct Terms {
    words: Vec<String>,
    patterns: Vec<Regex>,
    allow: Vec<String>,
}

/// One match: the bytes of the text it covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub start: usize,
    pub end: usize,
    pub matched: String,
}

/// A pattern that is not a regular expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadPattern(pub String);

impl Terms {
    /// The terms of `words` and `patterns`, without what `allow` lists.
    ///
    /// # Errors
    /// The first pattern that does not compile.
    pub fn new(
        words: &[String],
        patterns: &[String],
        allow: &[String],
    ) -> Result<Self, BadPattern> {
        let allow: Vec<String> = allow.iter().map(|word| word.to_ascii_lowercase()).collect();
        let mut words: Vec<String> = words
            .iter()
            .map(|word| word.trim().to_ascii_lowercase())
            .filter(|word| !word.is_empty() && !allow.contains(word))
            .collect();

        words.sort_by(|left, right| right.len().cmp(&left.len()).then_with(|| left.cmp(right)));
        words.dedup();

        let flags = Flags {
            icase: true,
            unicode: true,
            ..Flags::default()
        };
        let patterns = patterns
            .iter()
            .map(|pattern| {
                Regex::with_flags(pattern, flags)
                    .map_err(|_unsupported| BadPattern(pattern.clone()))
            })
            .collect::<Result<_, _>>()?;

        Ok(Self {
            words,
            patterns,
            allow,
        })
    }

    /// Every match in `text`, in order; a match inside a longer one is left out.
    #[must_use]
    pub fn scan(&self, text: &str) -> Vec<Finding> {
        let low = text.to_ascii_lowercase();
        let mut spans: Vec<(usize, usize)> = Vec::new();

        for word in &self.words {
            spans.extend(
                low.match_indices(word.as_str())
                    .map(|(at, _)| (at, at.saturating_add(word.len())))
                    .filter(|&(start, end)| stands_alone(&low, start, end)),
            );
        }

        for pattern in &self.patterns {
            spans.extend(
                pattern
                    .find_iter(text)
                    .map(|found| (found.start(), found.end()))
                    .filter(|(start, end)| end > start),
            );
        }

        spans.sort_by_key(|&(start, end)| (start, core::cmp::Reverse(end)));

        let mut reached = 0;
        let mut findings = Vec::new();

        for (start, end) in spans {
            if end <= reached {
                continue;
            }
            let Some(matched) = text.get(start..end) else {
                continue;
            };
            if self.allow.contains(&matched.to_ascii_lowercase()) {
                continue;
            }

            reached = end;
            findings.push(Finding {
                start,
                end,
                matched: matched.to_owned(),
            });
        }

        findings
    }
}

/// Not part of a longer word: a letter or digit at either edge of the match has none beside it.
fn stands_alone(text: &str, start: usize, end: usize) -> bool {
    let word = |found: Option<char>| found.is_some_and(char::is_alphanumeric);
    let (Some(before), Some(inside), Some(after)) =
        (text.get(..start), text.get(start..end), text.get(end..))
    else {
        return false;
    };

    !(word(inside.chars().next()) && word(before.chars().next_back())
        || word(inside.chars().next_back()) && word(after.chars().next()))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::Terms;

    fn owned(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[rstest]
    #[case::whole("see Acme-API now", &["Acme-API"])]
    #[case::inside_a_word("see xacme-apiy", &[])]
    #[case::before_punctuation("acme-api's build", &["acme-api"])]
    #[case::longest_wins("globex/acme-api", &["globex/acme-api"])]
    #[case::path("in /home/jdoe/src", &["/home/jdoe"])]
    #[case::pattern("fixes OPS-12", &["OPS-12"])]
    #[case::allowed("the initech team", &[])]
    fn finds_only_whole_unallowed_terms(#[case] text: &str, #[case] want: &[&str]) {
        let terms = Terms::new(
            &owned(&["acme-api", "globex/acme-api", "/home/jdoe", "initech"]),
            &owned(&[r"\bOPS-\d+\b"]),
            &owned(&["Initech"]),
        )
        .unwrap();

        let got: Vec<String> = terms
            .scan(text)
            .into_iter()
            .map(|finding| finding.matched)
            .collect();

        assert_eq!(got, owned(want));
    }
}
