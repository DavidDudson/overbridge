//! Forgetting a workspace's progress facts (`clearLocalFacts` of `src/progress-facts.ts`).

use std::convert::Infallible;

use ob_fs::{LockPolicy, SystemPace, update_json};
use serde_json::{Value, json};

use crate::Ctx;

/// The version `src/progress-facts.ts` writes next to the facts.
const FACTS_VERSION: u64 = 2;

/// Drop `ws`'s facts under the writers' lock, so new work on the workspace does not inherit the last item's checks and reviews. Best
/// effort, as TypeScript is: the bar is a view.
pub(crate) fn clear_local_facts(ctx: &Ctx<'_>, ws: &str) {
    let folder = ctx.env.meta().join("progress");
    let file = folder.join(format!("{ws}.json"));
    let lock = folder.join(format!("{ws}.json.lock"));

    if std::fs::create_dir_all(&folder).is_err() {
        return;
    }
    drop(update_json(
        &file,
        (&lock, LockPolicy::default()),
        &SystemPace,
        || json!({}),
        |facts: &mut Value| -> Result<(), Infallible> {
            *facts = json!({ "v": FACTS_VERSION });

            Ok(())
        },
    ));
}
