//! `request.allow`: argv lists that may run with no click.

use ob_request_policy::{Rules, Verdict, program_verdict};
use ob_shellview::Vocabulary;
use serde_json::Value;

use crate::problems::Problems;

/// A list of strings that could ever be requested, kept as written.
pub(crate) fn allow_entry(
    pred: &mut Problems,
    vocabulary: Vocabulary,
    idx: usize,
    entry: &Value,
) -> Option<Value> {
    let place = format!("request.allow[{idx}]");
    let argv: Option<Vec<String>> = entry.as_array().and_then(|items| {
        items
            .iter()
            .map(|item| item.as_str().map(str::to_owned))
            .collect()
    });
    let Some(argv) = argv else {
        pred.add(&place, "expected a list of strings: the exact argv");

        return None;
    };

    let rules = Rules {
        vocabulary,
        next_major: pred.next_major,
    };

    match program_verdict(&argv, rules) {
        Verdict::Ok => Some(entry.clone()),
        Verdict::Deny(reason) | Verdict::Manual(reason) => {
            pred.add(&place, &format!("can never be requested: {reason}"));

            None
        }
    }
}
