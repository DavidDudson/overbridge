//! Human involvement: prompts a person sent, their lengths, and the questions and permission prompts put to them (`src/human-stats.ts`).

use serde_json::Value;

use crate::num::num;

/// Upper bounds, in characters, of the length buckets; one more bucket holds everything longer.
const BUCKET_LIMITS: [f64; 4] = [20.0, 100.0, 500.0, 2000.0];

/// `Stats`: counts and lengths only, never the text.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Stats {
    /// Prompts a person sent, apart from the ones the watch typed.
    pub prompts: f64,
    /// Prompts typed by automation.
    pub auto: f64,
    /// Human prompts whose length was recorded.
    pub measured: f64,
    /// Characters over the measured prompts.
    pub chars: f64,
    /// The longest measured prompt.
    pub max_chars: f64,
    /// Measured prompts per length bucket.
    pub buckets: [f64; 5],
    /// Questions and plan approvals put to the user.
    pub questions_asked: f64,
    /// Questions whose call finished.
    pub questions_answered: f64,
    /// Questions whose call failed.
    pub questions_declined: f64,
    /// Permission and elicitation prompts.
    pub permissions_asked: f64,
    /// Prompts after which the tool ran.
    pub permissions_answered: f64,
    /// Prompts after which the tool failed.
    pub permissions_declined: f64,
}

/// The bucket a prompt of `chars` characters falls in.
fn bucket_of(chars: f64) -> usize {
    BUCKET_LIMITS
        .iter()
        .position(|limit| chars <= *limit)
        .unwrap_or(BUCKET_LIMITS.len())
}

impl Stats {
    /// `addPrompt`: count one prompt. `chars` is none for a record from before lengths were kept.
    pub(crate) fn add_prompt(&mut self, chars: Option<f64>, auto: bool) {
        if auto {
            self.auto += 1.0;
            return;
        }
        self.prompts += 1.0;
        let Some(chars) = chars else {
            return;
        };
        self.measured += 1.0;
        self.chars += chars;
        self.max_chars = self.max_chars.max(chars);
        if let Some(bucket) = self.buckets.get_mut(bucket_of(chars)) {
            *bucket += 1.0;
        }
    }

    /// `addHuman`: add `from` into this.
    pub(crate) fn add(&mut self, from: &Self) {
        self.prompts += from.prompts;
        self.auto += from.auto;
        self.measured += from.measured;
        self.chars += from.chars;
        self.max_chars = self.max_chars.max(from.max_chars);
        for (into, count) in self.buckets.iter_mut().zip(from.buckets) {
            *into += count;
        }
        self.questions_asked += from.questions_asked;
        self.questions_answered += from.questions_answered;
        self.questions_declined += from.questions_declined;
        self.permissions_asked += from.permissions_asked;
        self.permissions_answered += from.permissions_answered;
        self.permissions_declined += from.permissions_declined;
    }

    /// As `JSON.stringify` writes it.
    #[must_use]
    pub(crate) fn to_json(self) -> Value {
        let mut meta = serde_json::Map::new();
        for (key, value) in [
            ("prompts", self.prompts),
            ("auto", self.auto),
            ("measured", self.measured),
            ("chars", self.chars),
            ("maxChars", self.max_chars),
        ] {
            meta.insert(key.to_owned(), num(value));
        }
        meta.insert(
            "buckets".to_owned(),
            Value::Array(self.buckets.iter().map(|count| num(*count)).collect()),
        );
        for (key, value) in [
            ("questionsAsked", self.questions_asked),
            ("questionsAnswered", self.questions_answered),
            ("questionsDeclined", self.questions_declined),
            ("permissionsAsked", self.permissions_asked),
            ("permissionsAnswered", self.permissions_answered),
            ("permissionsDeclined", self.permissions_declined),
        ] {
            meta.insert(key.to_owned(), num(value));
        }
        Value::Object(meta)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case(0.0, 0)]
    #[case(20.0, 0)]
    #[case(21.0, 1)]
    #[case(100.0, 1)]
    #[case(500.0, 2)]
    #[case(2000.0, 3)]
    #[case(2001.0, 4)]
    fn a_prompt_lands_in_the_first_bucket_that_holds_it(#[case] chars: f64, #[case] bucket: usize) {
        assert_eq!(bucket_of(chars), bucket);
    }

    #[test]
    fn an_automated_or_unmeasured_prompt_adds_no_length() {
        let mut hours = Stats::default();
        hours.add_prompt(Some(50.0), true);
        hours.add_prompt(None, false);
        hours.add_prompt(Some(150.0), false);
        assert_eq!(
            hours.to_json().to_string(),
            r#"{"prompts":2,"auto":1,"measured":1,"chars":150,"maxChars":150,"buckets":[0,0,1,0,0],"questionsAsked":0,"questionsAnswered":0,"questionsDeclined":0,"permissionsAsked":0,"permissionsAnswered":0,"permissionsDeclined":0}"#
        );
    }
}
