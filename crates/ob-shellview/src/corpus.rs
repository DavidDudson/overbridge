//! Replays one corpus case (see `tools/shellview-corpus.ts`): the same object the TypeScript recorder wrote, with every output
//! field computed here. Used by the corpus test and the differential example; not part of the crate's API proper.

use serde_json::{Map, Value};

use crate::{
    backticked_data, bash_pattern, cd_target, failure_class, output_size, path_view,
    script_profile, shell_view, strip_heredocs,
};

fn text(case: &Value, key: &str) -> String {
    case.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn some(opt: Option<String>) -> Value {
    opt.map_or(Value::Null, Value::String)
}

/// The record for `case`: its input fields as given, plus the outputs this crate computes for them.
pub fn replay(case: &Value) -> Value {
    let mut out: Map<String, Value> = case.as_object().cloned().unwrap_or_default();

    match case.get("k").and_then(Value::as_str) {
        Some("fail") => {
            let interrupted = case.get("int").and_then(Value::as_bool).unwrap_or(false);

            out.insert(
                "cls".to_owned(),
                Value::String(failure_class(&text(case, "err"), interrupted)),
            );
        }
        Some("size") => {
            let size =
                output_size(case.get("resp")).and_then(|output| serde_json::to_value(output).ok());

            out.insert("size".to_owned(), size.unwrap_or(Value::Null));
        }
        _ => {
            let cmd = text(case, "cmd");
            let view = shell_view(&cmd);
            let pattern = bash_pattern(&cmd);

            out.insert("strip".to_owned(), Value::String(strip_heredocs(&cmd)));
            out.insert("bt".to_owned(), some(backticked_data(&cmd)));
            out.insert("path".to_owned(), Value::String(path_view(&view)));
            out.insert("view".to_owned(), Value::String(view));
            out.insert("cd".to_owned(), some(cd_target(&cmd)));
            out.insert("pat".to_owned(), Value::String(pattern.pattern));
            out.insert("segs".to_owned(), Value::from(pattern.segs));
            out.insert("pipes".to_owned(), Value::from(pattern.pipes));
            out.insert(
                "script".to_owned(),
                script_profile(&cmd)
                    .and_then(|output| serde_json::to_value(output).ok())
                    .unwrap_or(Value::Null),
            );
        }
    }

    Value::Object(out)
}
