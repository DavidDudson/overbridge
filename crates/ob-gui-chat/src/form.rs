//! Every question of one ask, answered together.

use std::collections::{BTreeMap, BTreeSet};

use crate::prompts::Question;

/// The answer a question left unanswered is sent with.
pub const LEFT_TO_CLAUDE: &str = "The user left this one to you";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Entry {
    picked: BTreeSet<usize>,
    own: String,
}

fn suggest(entry: Entry, asked: &Question) -> Entry {
    if !entry.picked.is_empty() || !entry.own.is_empty() {
        return entry;
    }
    let picks = if asked.multi { usize::MAX } else { 1 };
    let picked = asked
        .options
        .iter()
        .enumerate()
        .filter(|(_, option)| option.suggested())
        .map(|(index, _)| index)
        .take(picks)
        .collect();

    Entry { picked, ..entry }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Form {
    questions: Vec<Question>,
    /// One per question.
    entries: Vec<Entry>,
}

impl Form {
    #[must_use]
    pub fn new(questions: Vec<Question>) -> Self {
        let entries = vec![Entry::default(); questions.len()];

        Self { questions, entries }
    }

    #[must_use]
    pub fn questions(&self) -> &[Question] {
        &self.questions
    }

    #[must_use]
    pub fn picked(&self, question: usize, option: usize) -> bool {
        self.entries
            .get(question)
            .is_some_and(|entry| entry.picked.contains(&option))
    }

    /// Empty when the user wrote nothing.
    #[must_use]
    pub fn own(&self, question: usize) -> &str {
        self.entries
            .get(question)
            .map_or("", |entry| entry.own.as_str())
    }

    #[must_use]
    pub fn answered(&self, question: usize) -> bool {
        self.answer(question).is_some()
    }

    /// Flips `option` of a pick-any question; on any other it replaces the pick and the own words.
    #[must_use]
    pub fn with_toggled(self, question: usize, option: usize) -> Self {
        let Some(asked) = self.questions.get(question) else {
            return self;
        };
        if option >= asked.options.len() {
            return self;
        }
        let multi = asked.multi;

        self.with_entry(question, |entry| {
            if !multi {
                return Entry {
                    picked: [option].into(),
                    own: String::new(),
                };
            }
            let flipped = entry
                .picked
                .symmetric_difference(&[option].into())
                .copied()
                .collect();

            Entry {
                picked: flipped,
                ..entry
            }
        })
    }

    /// The user's own words, which on a pick-one question replace the pick.
    #[must_use]
    pub fn with_own(self, question: usize, text: &str) -> Self {
        let multi = self
            .questions
            .get(question)
            .is_some_and(|asked| asked.multi);
        let own = text.trim().to_owned();

        self.with_entry(question, |entry| Entry {
            picked: if multi || own.is_empty() {
                entry.picked
            } else {
                BTreeSet::new()
            },
            own,
        })
    }

    /// Picks what Claude suggests wherever nothing is answered yet.
    #[must_use]
    pub fn with_suggestions(self) -> Self {
        let Self { questions, entries } = self;
        let entries = entries
            .into_iter()
            .zip(&questions)
            .map(|(entry, asked)| suggest(entry, asked))
            .collect();

        Self { questions, entries }
    }

    /// By question text; `None` while a question has no answer.
    #[must_use]
    pub fn answers(&self) -> Option<BTreeMap<String, String>> {
        self.questions
            .iter()
            .enumerate()
            .map(|(index, asked)| Some((asked.text.clone(), self.answer(index)?)))
            .collect()
    }

    #[must_use]
    pub fn answers_leaving_rest(&self) -> BTreeMap<String, String> {
        self.questions
            .iter()
            .enumerate()
            .map(|(index, asked)| {
                let answer = self
                    .answer(index)
                    .unwrap_or_else(|| LEFT_TO_CLAUDE.to_owned());

                (asked.text.clone(), answer)
            })
            .collect()
    }

    fn answer(&self, question: usize) -> Option<String> {
        let entry = self.entries.get(question)?;
        let options = &self.questions.get(question)?.options;
        let parts: Vec<&str> = entry
            .picked
            .iter()
            .filter_map(|index| options.get(*index))
            .map(|option| option.label.as_str())
            .chain(Some(entry.own.as_str()).filter(|own| !own.is_empty()))
            .collect();

        (!parts.is_empty()).then(|| parts.join(", "))
    }

    fn with_entry(self, question: usize, change: impl FnOnce(Entry) -> Entry) -> Self {
        let mut change = Some(change);
        let entries = self
            .entries
            .into_iter()
            .enumerate()
            .map(
                |(index, entry)| match change.take_if(|_| index == question) {
                    Some(change) => change(entry),
                    None => entry,
                },
            )
            .collect();

        Self { entries, ..self }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use crate::prompts::Choice;

    use super::*;

    fn asked(text: &str, labels: &[&str], multi: bool) -> Question {
        Question {
            header: String::new(),
            text: text.to_owned(),
            options: labels
                .iter()
                .map(|label| Choice {
                    label: (*label).to_owned(),
                    description: String::new(),
                    preview: None,
                })
                .collect(),
            multi,
        }
    }

    fn three() -> Form {
        Form::new(vec![
            asked("One?", &["a", "b (Recommended)"], false),
            asked("Some?", &["x", "y"], true),
            asked("Name?", &["keep", "drop"], false),
        ])
    }

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(question, answer)| ((*question).to_owned(), (*answer).to_owned()))
            .collect()
    }

    #[test]
    fn three_questions_become_one_answer_with_picks_and_own_words() {
        let form = three()
            .with_toggled(0, 0)
            .with_toggled(1, 1)
            .with_toggled(1, 0)
            .with_own(1, "and z")
            .with_toggled(2, 0)
            .with_own(2, " rename it ");

        assert_eq!(
            form.answers(),
            Some(map(&[
                ("One?", "a"),
                ("Some?", "x, y, and z"),
                ("Name?", "rename it"),
            ]))
        );
    }

    #[test]
    fn filling_the_picks_keeps_answers_given_and_the_rest_can_be_left() {
        let filled = three().with_suggestions();
        assert_eq!(filled.answers(), None);
        assert_eq!(
            filled.answers_leaving_rest(),
            map(&[
                ("One?", "b (Recommended)"),
                ("Some?", LEFT_TO_CLAUDE),
                ("Name?", LEFT_TO_CLAUDE),
            ])
        );

        let kept = three().with_toggled(0, 0).with_suggestions();
        assert!(kept.picked(0, 0));
        assert!(!kept.picked(0, 1));
    }
}
