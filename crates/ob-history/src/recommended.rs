//! `history --by recommended`: how often an answered question took the option marked "(Recommended)", as counts by skill
//! and by header. It is folded from the asks on each read and nothing is stored.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Map, Value};

use crate::{asks, store};

const MARK: &str = "(recommended)";
/// A header with fewer counted answers than this is summed into [`OTHER`].
const HEADER_FLOOR: u64 = 5;
const OTHER: &str = "(other)";
/// The hook cuts an option label to this many UTF-16 units, and an answer much later.
const LABEL_CUT: usize = 300;

/// One answered question, by what was picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pick {
    Recommended { noted: bool },
    Listed,
    Custom,
    Unmarked,
    Multi,
}

/// Counts of answered questions. `noted` is part of `recommended`; `unmarked` and `multi` are outside the rate.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    pub recommended: u64,
    pub noted: u64,
    pub other: u64,
    pub custom: u64,
    pub unmarked: u64,
    pub multi: u64,
}

impl Tally {
    fn with(mut self, pick: Pick) -> Self {
        match pick {
            Pick::Recommended { noted } => {
                self.recommended = self.recommended.saturating_add(1);
                self.noted = self.noted.saturating_add(u64::from(noted));
            }
            Pick::Listed => self.other = self.other.saturating_add(1),
            Pick::Custom => self.custom = self.custom.saturating_add(1),
            Pick::Unmarked => self.unmarked = self.unmarked.saturating_add(1),
            Pick::Multi => self.multi = self.multi.saturating_add(1),
        }

        self
    }

    const fn plus(self, more: Self) -> Self {
        Self {
            recommended: self.recommended.saturating_add(more.recommended),
            noted: self.noted.saturating_add(more.noted),
            other: self.other.saturating_add(more.other),
            custom: self.custom.saturating_add(more.custom),
            unmarked: self.unmarked.saturating_add(more.unmarked),
            multi: self.multi.saturating_add(more.multi),
        }
    }

    /// The answers the rate is taken over.
    #[must_use]
    pub const fn counted(self) -> u64 {
        self.recommended
            .saturating_add(self.other)
            .saturating_add(self.custom)
    }

    /// The share that took the recommendation, in whole percent; none with nothing counted.
    #[must_use]
    pub const fn rate(self) -> Option<u64> {
        let counted = self.counted();

        self.recommended
            .saturating_mul(100)
            .saturating_add(counted / 2)
            .checked_div(counted)
    }
}

/// The counts over every answered question, then per skill and per header, most counted first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub total: Tally,
    pub skills: Vec<(String, Tally)>,
    pub headers: Vec<(String, Tally)>,
}

fn string<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn pick(question: &Value) -> Option<Pick> {
    let answer = Some(string(question, "answer")).filter(|text| !text.is_empty())?;

    if question.get("multi").and_then(Value::as_bool) == Some(true) {
        return Some(Pick::Multi);
    }

    let labels: Vec<&str> = question
        .get("options")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|option| whole(string(option, "label"), answer))
        .collect();
    let marked = |label: &str| label.to_ascii_lowercase().contains(MARK);

    Some(
        match (
            labels.iter().any(|label| marked(label)),
            labels.contains(&answer),
        ) {
            (false, _) => Pick::Unmarked,
            (true, true) if marked(answer) => Pick::Recommended {
                noted: !string(question, "note").is_empty(),
            },
            (true, true) => Pick::Listed,
            (true, false) => Pick::Custom,
        },
    )
}

/// `answer` in place of a label the hook cut short of it.
fn whole<'a>(label: &'a str, answer: &'a str) -> &'a str {
    // A cut never splits a surrogate pair, so it can stop one unit short.
    let cut = label.encode_utf16().count() >= LABEL_CUT.saturating_sub(1);

    if cut && answer.starts_with(label) {
        answer
    } else {
        label
    }
}

fn grouped<'a>(picks: impl Iterator<Item = (&'a str, Pick)>) -> BTreeMap<&'a str, Tally> {
    picks.fold(BTreeMap::new(), |mut groups, (name, pick)| {
        let tally: &mut Tally = groups.entry(name).or_default();

        *tally = tally.with(pick);
        groups
    })
}

fn ranked(groups: impl Iterator<Item = (String, Tally)>) -> Vec<(String, Tally)> {
    let mut rows: Vec<(String, Tally)> = groups.collect();

    rows.sort_by(|first, second| {
        second
            .1
            .counted()
            .cmp(&first.1.counted())
            .then_with(|| first.0.cmp(&second.0))
    });
    rows
}

/// The counts over `asks` as [`asks::read`] gives them.
fn tally<'a>(asks: impl IntoIterator<Item = &'a Value>) -> Report {
    let picks: Vec<(&str, &str, Pick)> = asks
        .into_iter()
        .flat_map(|ask| {
            let skill = Some(string(ask, "skill"))
                .filter(|name| !name.is_empty())
                .unwrap_or("-");

            ask.get("questions")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(move |question| {
                    Some((skill, string(question, "header"), pick(question)?))
                })
        })
        .collect();
    let total = picks
        .iter()
        .fold(Tally::default(), |sum, (_, _, pick)| sum.with(*pick));
    let skills = grouped(picks.iter().map(|(skill, _, pick)| (*skill, *pick)));
    let (shown, rest): (Vec<_>, Vec<_>) =
        grouped(picks.iter().map(|(_, header, pick)| (*header, *pick)))
            .into_iter()
            .partition(|(_, tally)| tally.counted() >= HEADER_FLOOR);
    let folded = (!rest.is_empty()).then(|| {
        let sum = rest
            .iter()
            .fold(Tally::default(), |sum, (_, tally)| sum.plus(*tally));

        (OTHER.to_owned(), sum)
    });
    let owned = |(name, tally): (&str, Tally)| (name.to_owned(), tally);

    Report {
        total,
        skills: ranked(skills.into_iter().map(owned)),
        headers: ranked(shown.into_iter().map(owned))
            .into_iter()
            .chain(folded)
            .collect(),
    }
}

/// The report over the asks at or after `since` of `ws`, or of every workspace.
#[must_use]
pub fn read(meta: &Path, logs: &dyn store::Logs, ws: Option<&str>, since: f64) -> Report {
    tally(&asks::read(meta, logs, ws, since))
}

/// A report over every workspace for each of `sinces`, reading the asks once.
#[must_use]
pub fn windows<const N: usize>(
    meta: &Path,
    logs: &dyn store::Logs,
    sinces: [f64; N],
) -> [Report; N] {
    let first = sinces.into_iter().fold(f64::INFINITY, f64::min);
    let asks = asks::read(meta, logs, None, first);

    sinces.map(|since| {
        tally(
            asks.iter()
                .filter(|ask| ask.get("at").and_then(Value::as_f64) >= Some(since)),
        )
    })
}

fn model(name: Option<&str>, tally: Tally) -> Value {
    let named = name.map(|name| ("name".to_owned(), Value::from(name)));
    let counts = [
        ("recommended", tally.recommended),
        ("noted", tally.noted),
        ("other", tally.other),
        ("custom", tally.custom),
        ("unmarked", tally.unmarked),
        ("multi", tally.multi),
    ]
    .into_iter()
    .chain(tally.rate().map(|rate| ("rate", rate)))
    .map(|(key, count)| (key.to_owned(), Value::from(count)));

    Value::Object(named.into_iter().chain(counts).collect::<Map<_, _>>())
}

pub(crate) fn to_json(report: &Report) -> Value {
    let list = |rows: &[(String, Tally)]| {
        Value::Array(
            rows.iter()
                .map(|(name, tally)| model(Some(name), *tally))
                .collect(),
        )
    };
    let mut out = Map::new();

    out.insert("total".to_owned(), model(None, report.total));
    out.insert("skills".to_owned(), list(&report.skills));
    out.insert("headers".to_owned(), list(&report.headers));

    Value::Object(out)
}

fn line(name: &str, tally: Tally) -> String {
    let rate = tally
        .rate()
        .map_or_else(|| "-".to_owned(), |rate| format!("{rate}%"));

    format!(
        "{name:<24} {rate:>5} {:>6} {:>6} {:>6} {:>6} {:>8} {:>6}",
        tally.recommended, tally.other, tally.custom, tally.noted, tally.unmarked, tally.multi,
    )
}

pub(crate) fn lines(report: &Report) -> Vec<String> {
    let section = |title: &str, rows: &[(String, Tally)]| {
        let head = format!(
            "{title:<24} {:>5} {:>6} {:>6} {:>6} {:>6} {:>8} {:>6}",
            "rate", "rec", "other", "custom", "noted", "unmarked", "multi"
        );

        std::iter::once(head)
            .chain(rows.iter().map(|(name, tally)| line(name, *tally)))
            .collect::<Vec<_>>()
    };
    let total = [("total".to_owned(), report.total)];

    [
        section("answered", &total),
        section("skill", &report.skills),
        section("header", &report.headers),
    ]
    .join(&String::new())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    #[test]
    fn a_label_the_hook_cut_still_matches_its_answer() {
        let answer = format!("{} (Recommended)", "a".repeat(300));
        let cut = json!({
            "options": [{ "label": "a".repeat(300) }, { "label": "B" }],
            "answer": answer,
        });

        assert_eq!(pick(&cut), Some(Pick::Recommended { noted: false }));
    }

    fn asked(header: &str, answer: &str) -> Value {
        json!({
            "header": header,
            "options": [{ "label": "A (Recommended)" }, { "label": "B" }],
            "answer": answer,
        })
    }

    #[rstest]
    #[case::recommended(json!({}), "A (Recommended)", Some(Pick::Recommended { noted: false }))]
    #[case::noted(json!({ "note": "but" }), "A (Recommended)", Some(Pick::Recommended { noted: true }))]
    #[case::listed(json!({}), "B", Some(Pick::Listed))]
    #[case::custom(json!({}), "neither", Some(Pick::Custom))]
    #[case::unanswered(json!({}), "", None)]
    #[case::multi(json!({ "multi": true }), "A (Recommended), B", Some(Pick::Multi))]
    #[case::unmarked(json!({ "options": [{ "label": "A" }] }), "A", Some(Pick::Unmarked))]
    fn a_question_counts_by_its_answer(
        #[case] extra: Value,
        #[case] answer: &str,
        #[case] want: Option<Pick>,
    ) {
        let mut question = asked("H", answer);

        for (key, value) in extra.as_object().unwrap() {
            question[key] = value.clone();
        }

        assert_eq!(pick(&question), want);
    }

    #[test]
    fn each_window_counts_only_the_asks_since_its_start() {
        let meta = tempfile::tempdir().unwrap();
        let asked = |id: &str, at: u64| json!({ "event": "asked", "id": id, "at": at, "questions": [asked("H", "")] });
        let answered =
            |id: &str| json!({ "event": "answered", "id": id, "answers": [{ "answer": "B" }] });
        let lines = [
            asked("a", 1000),
            answered("a"),
            asked("b", 5000),
            answered("b"),
        ]
        .map(|row| row.to_string())
        .join("\n");

        std::fs::create_dir_all(meta.path().join("asks")).unwrap();
        std::fs::write(meta.path().join("asks/ws.jsonl"), lines).unwrap();

        let logs = store::Files(meta.path());
        let counted =
            windows(meta.path(), &logs, [3000.0, 0.0]).map(|report| report.total.counted());

        assert_eq!(counted, [1, 2]);
    }

    #[test]
    fn headers_under_the_floor_are_summed() {
        let questions: Vec<Value> = std::iter::repeat_n(asked("Ship", "A (Recommended)"), 4)
            .chain([
                asked("Ship", "B"),
                asked("Scope", "B"),
                asked("Plan", "typed"),
            ])
            .collect();

        let report = tally(&[json!({ "skill": "plan", "questions": questions })]);
        let rows: Vec<(&str, u64, Option<u64>)> = report
            .headers
            .iter()
            .map(|(name, tally)| (name.as_str(), tally.counted(), tally.rate()))
            .collect();

        assert_eq!(rows, [("Ship", 5, Some(80)), ("(other)", 2, Some(0))]);
        assert_eq!(report.total.rate(), Some(57));
    }
}
