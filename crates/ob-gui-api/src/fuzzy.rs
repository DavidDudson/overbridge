//! Fuzzy matching for search fields: which text a query finds, and where to highlight it.

use std::ops::Range;

/// What was typed into a search field, split at spaces; each term has to be found somewhere.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    terms: Vec<String>,
}

impl Query {
    #[must_use]
    pub fn new(typed: &str) -> Self {
        Self {
            terms: typed.split_whitespace().map(str::to_lowercase).collect(),
        }
    }

    /// An empty query finds everything.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    /// Whether each term is found in at least one of `texts`.
    #[must_use]
    pub fn finds<S: AsRef<str>>(&self, texts: &[S]) -> bool {
        self.terms.iter().all(|term| {
            texts
                .iter()
                .any(|text| found(term, text.as_ref()).is_some())
        })
    }

    /// The terms none of `texts` holds.
    #[must_use]
    pub fn missing_from<S: AsRef<str>>(&self, texts: &[S]) -> Self {
        let lacking = |term: &&String| {
            !texts
                .iter()
                .any(|text| found(term, text.as_ref()).is_some())
        };

        Self {
            terms: self.terms.iter().filter(lacking).cloned().collect(),
        }
    }

    /// The byte ranges of `text` to highlight, in order and not touching.
    #[must_use]
    pub fn ranges(&self, text: &str) -> Vec<Range<usize>> {
        let mut spans: Vec<Range<usize>> = self
            .terms
            .iter()
            .filter_map(|term| found(term, text))
            .flatten()
            .collect();
        spans.sort_by_key(|span| span.start);

        spans.into_iter().fold(Vec::new(), |mut joined, span| {
            match joined.last_mut() {
                Some(last) if span.start <= last.end => last.end = last.end.max(span.end),
                Some(_) | None => joined.push(span),
            }
            joined
        })
    }
}

/// Where the characters of the lowercase `term` sit in `text`, ignoring case: its first unbroken
/// occurrence, else the earliest characters in order.
fn found(term: &str, text: &str) -> Option<Vec<Range<usize>>> {
    let wanted: Vec<char> = term.chars().collect();
    // Each lowercase character with the bytes of the one it came from.
    let lowered: Vec<(Range<usize>, char)> = text
        .char_indices()
        .flat_map(|(at, next)| {
            let span = at..at.saturating_add(next.len_utf8());
            next.to_lowercase().map(move |lower| (span.clone(), lower))
        })
        .collect();
    let unbroken = lowered
        .windows(wanted.len().max(1))
        .find(|window| window.iter().map(|(_, lower)| lower).eq(&wanted));
    if let Some(window) = unbroken {
        return Some(window.iter().map(|(span, _)| span.clone()).collect());
    }
    let mut rest = lowered.iter();

    wanted
        .iter()
        .map(|letter| {
            rest.find(|(_, lower)| lower == letter)
                .map(|(span, _)| span.clone())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::Query;

    /// What is typed, the text, and the byte ranges it highlights.
    type Case = (&'static str, &'static str, &'static [(usize, usize)]);

    #[test]
    fn highlight_ranges_follow_the_matched_characters() {
        let cases: [Case; 9] = [
            ("", "sidebar", &[]),
            ("side", "Sidebar", &[(0, 4)]),
            ("sbr", "sidebar", &[(0, 1), (4, 5), (6, 7)]),
            ("bar", "b-a-r bar", &[(6, 9)]),
            ("BAR", "sidebar", &[(4, 7)]),
            ("side bar", "sidebar", &[(0, 7)]),
            ("ebar side", "sidebar", &[(0, 7)]),
            ("é", "café", &[(3, 5)]),
            ("xyz", "sidebar", &[]),
        ];
        for (typed, text, expect) in cases {
            let ranges: Vec<(usize, usize)> = Query::new(typed)
                .ranges(text)
                .into_iter()
                .map(|range| (range.start, range.end))
                .collect();

            assert_eq!(ranges, expect, "{typed:?} in {text:?}");
        }
    }

    #[test]
    fn every_term_must_be_found_in_some_text() {
        let texts = ["gh-app-12", "Fuzzy search", "#3163"];
        let cases = [
            ("", true),
            ("fzs", true),
            ("3163", true),
            ("fuzzy gh", true),
            ("fuzzy zebra", false),
            ("zf", false),
        ];
        for (typed, expect) in cases {
            assert_eq!(Query::new(typed).finds(&texts), expect, "{typed:?}");
        }
    }

    #[test]
    fn the_missing_terms_are_those_no_text_holds() {
        let left = Query::new("fuzzy 3163 main").missing_from(&["Fuzzy search"]);

        assert_eq!(left, Query::new("3163 main"));
    }
}
