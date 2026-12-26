use std::convert::Infallible;
use std::path::Path;

use serde_json::{Value, json};

use crate::{LockPolicy, SystemPace, update_json};

/// Change `<meta>/progress/<ws>.json` under its writers' lock. Best effort: the facts only draw a view.
pub fn update_progress(meta: &Path, ws: &str, change: impl FnOnce(&mut Value)) {
    let folder = meta.join("progress");

    if std::fs::create_dir_all(&folder).is_err() {
        return;
    }
    drop(update_json(
        &folder.join(format!("{ws}.json")),
        (
            &folder.join(format!("{ws}.json.lock")),
            LockPolicy::default(),
        ),
        &SystemPace,
        || json!({}),
        |facts: &mut Value| -> Result<(), Infallible> {
            change(facts);

            Ok(())
        },
    ));
}
