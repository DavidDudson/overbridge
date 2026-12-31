//! `proto/schemas/chat-*.schema.json` describe the types; `OB_CHAT_BLESS=1` rewrites them.

use std::fs;
use std::path::Path;

use ob_chat::{ChatCommand, ChatEvent};
use pretty_assertions::assert_eq;
use rstest::rstest;
use schemars::{Schema, schema_for};

#[rstest]
#[case::event("chat-event", schema_for!(ChatEvent))]
#[case::command("chat-command", schema_for!(ChatCommand))]
fn the_schema_file_is_current(#[case] name: &str, #[case] schema: Schema) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("../../proto/schemas/{name}.schema.json"));
    let want = format!("{}\n", serde_json::to_string_pretty(&schema).unwrap());
    if std::env::var_os("OB_CHAT_BLESS").is_some() {
        fs::write(&path, &want).unwrap();
    }

    assert_eq!(fs::read_to_string(path).unwrap(), want);
}
