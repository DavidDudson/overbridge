//! The `request.allow` list of the root config: argv lists that may run with no click.

use ob_request_policy::{Verdict, program_verdict};
use serde_json::Value;

use crate::problems::Problems;

/// One `request.allow` entry: a list of strings that could ever be requested, kept as written.
pub(crate) fn allow_entry(pred: &mut Problems, idx: usize, entry: &Value) -> Option<Value> {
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

    match program_verdict(&argv) {
        Verdict::Ok => Some(entry.clone()),
        Verdict::Deny(reason) | Verdict::Manual(reason) => {
            pred.add(&place, &format!("can never be requested: {reason}"));

            None
        }
    }
}
