use std::path::{Path, PathBuf};

use ob_cli::Env;
use serde_json::{Value, json};

use super::{is_review_environment, status};

pub(super) fn path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("review-progress").join(format!("{ws}.json"))
}

pub(super) fn start(env: &Env, dir: &Path, plan: &str) {
    let Some(ws) = env
        .name
        .as_deref()
        .filter(|ws| is_review_environment(env, ws))
    else {
        return;
    };
    let Some(expected) = serde_json::from_str::<Value>(plan)
        .ok()
        .and_then(|plan| plan.as_object().and_then(status::expected))
    else {
        return;
    };
    let file = path(&env.meta(), ws);
    let text = format!("{}\n", json!({ "dir": dir, "expected": expected }));

    if file
        .parent()
        .is_some_and(|folder| std::fs::create_dir_all(folder).is_ok())
    {
        drop(std::fs::write(file, text));
    }
}
