//! Fuzzy matching for search fields: which text a query finds, and where to highlight it.

use std::cell::RefCell;
use std::ops::Range;

use nucleo_matcher::pattern::{Atom, AtomKind, CaseMatching, Normalization};
use nucleo_matcher::{Config, Matcher, Utf32Str};

thread_local! {
    // Reused: a matcher owns a large scratch buffer, and lists are searched on every draw.
    static MATCHER: RefCell<Matcher> = RefCell::new(Matcher::new(Config::DEFAULT));
}

/// What was typed into a search field, split at spaces; each term has to be found somewhere.
///
/// A term is found when its characters occur in order, ignoring case. A plain letter also finds
/// its accented forms. `^`, `$`, `!` and `'` are ordinary characters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    terms: Vec<Atom>,
}

impl Query {
    #[must_use]
    pub fn new(typed: &str) -> Self {
        let term = |word| {
            Atom::new(
                word,
                CaseMatching::Ignore,
                Normalization::Smart,
                AtomKind::Fuzzy,
                false,
            )
        };

        Self {
            terms: typed.split_whitespace().map(term).collect(),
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
        self.score(texts).is_some()
    }

    /// How well `texts` match, higher being better: each term's best score in any of them, summed.
    /// `None` when a term is in none of them.
    #[must_use]
    pub fn score<S: AsRef<str>>(&self, texts: &[S]) -> Option<u32> {
        let texts: Vec<(&str, Vec<char>)> = texts
            .iter()
            .map(|text| (text.as_ref(), text.as_ref().chars().collect()))
            .collect();

        MATCHER.with_borrow_mut(|matcher| {
            self.terms.iter().try_fold(0_u32, |sum, term| {
                let best = texts
                    .iter()
                    .filter_map(|(text, chars)| term.score(haystack(text, chars), matcher))
                    .max()?;

                Some(sum.saturating_add(u32::from(best)))
            })
        })
    }

    /// The terms none of `texts` holds.
    #[must_use]
    pub fn missing_from<S: AsRef<str>>(&self, texts: &[S]) -> Self {
        let lacking = |term: &&Atom| {
            let alone = Self {
                terms: vec![(*term).clone()],
            };

            !alone.finds(texts)
        };

        Self {
            terms: self.terms.iter().filter(lacking).cloned().collect(),
        }
    }

    /// The byte ranges of `text` to highlight, in order and not touching.
    #[must_use]
    pub fn ranges(&self, text: &str) -> Vec<Range<usize>> {
        let (spans, chars): (Vec<Range<usize>>, Vec<char>) = text
            .char_indices()
            .map(|(at, next)| (at..at.saturating_add(next.len_utf8()), next))
            .unzip();
        let mut hits = Vec::new();
        MATCHER.with_borrow_mut(|matcher| {
            for term in &self.terms {
                // A term the text lacks adds no indices.
                let _score = term.indices(haystack(text, &chars), matcher, &mut hits);
            }
        });
        hits.sort_unstable();

        hits.into_iter()
            .filter_map(|hit| spans.get(usize::try_from(hit).ok()?))
            .fold(Vec::new(), |mut joined, span| {
                match joined.last_mut() {
                    Some(last) if span.start <= last.end => last.end = last.end.max(span.end),
                    Some(_) | None => joined.push(span.clone()),
                }
                joined
            })
    }
}

/// ASCII text goes in as bytes: nucleo-matcher 0.3.1 misjudges where words start for a one-letter
/// term in a `char` slice.
const fn haystack<'text>(text: &'text str, chars: &'text [char]) -> Utf32Str<'text> {
    if text.is_ascii() {
        Utf32Str::Ascii(text.as_bytes())
    } else {
        Utf32Str::Unicode(chars)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::Query;

    /// What is typed, the text, and the byte ranges it highlights.
    type Case = (&'static str, &'static str, &'static [(usize, usize)]);

    #[test]
    fn highlight_ranges_follow_the_matched_characters() {
        let cases: [Case; 14] = [
            ("", "sidebar", &[]),
            ("side", "Sidebar", &[(0, 4)]),
            ("sbr", "sidebar", &[(0, 1), (4, 5), (6, 7)]),
            ("bar", "b-a-r bar", &[(6, 9)]),
            ("BAR", "sidebar", &[(4, 7)]),
            ("side bar", "sidebar", &[(0, 7)]),
            ("ebar side", "sidebar", &[(0, 7)]),
            ("é", "café", &[(3, 5)]),
            ("xyz", "sidebar", &[]),
            // The `b` that starts "bug", not the earlier one inside "sidebar".
            ("fb", "fix sidebar bug", &[(0, 1), (12, 13)]),
            ("m", "Alarm merge", &[(6, 7)]),
            ("resume", "Résumé", &[(0, 8)]),
            ("é", "cafe", &[]),
            ("^side", "sidebar", &[]),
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
    fn a_closer_match_scores_higher() {
        let query = Query::new("merge");
        let close = query.score(&["Merge main"]);
        let loose = query.score(&["Mark every page"]);

        assert!(close > loose && loose.is_some(), "{close:?} {loose:?}");
    }

    #[test]
    fn the_missing_terms_are_those_no_text_holds() {
        let left = Query::new("fuzzy 3163 main").missing_from(&["Fuzzy search"]);

        assert_eq!(left, Query::new("3163 main"));
    }
}
