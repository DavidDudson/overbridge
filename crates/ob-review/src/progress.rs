use std::path::{Path, PathBuf};

use ob_env::Env;
use ob_proto::state_view::StateError;
use serde_json::{Value, json};

use super::reviewers::LocalReviewer;
use super::{review_value, status};

pub(super) fn path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("review-progress").join(format!("{ws}.json"))
}

/// Why the running workspace's progress cannot be recorded: its state is damaged.
pub(super) fn damage(env: &Env) -> Option<StateError> {
    review_value(env, env.name.as_deref()?).err()
}

pub(super) fn start(env: &Env, local: &[LocalReviewer], dir: &Path, plan: &str) {
    let Some(ws) = env
        .name
        .as_deref()
        .filter(|ws| matches!(review_value(env, ws), Ok(Some(_))))
    else {
        return;
    };
    let Some(expected) = serde_json::from_str::<Value>(plan).ok().and_then(|plan| {
        plan.as_object()
            .and_then(|plan| status::expected(plan, local))
    }) else {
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

#[cfg(test)]
mod tests {
    use std::path::Path;

    use ob_env::Env;
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    use super::{path, start};
    use crate::testkit::REVIEWERS;

    #[test]
    fn a_plan_records_its_reviewers_only_in_a_review_environment() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().to_owned();
        let meta = root.join(".overbridge");
        std::fs::create_dir_all(&meta).expect("meta");
        std::fs::write(
            meta.join("state.json"),
            r#"{"workspaces":{"rev":{"review":{"slug":"a/b","pr":1}},"mine":{}}}"#,
        )
        .expect("state");
        let env = |ws: &str| Env {
            cwd: root.clone(),
            root: root.clone(),
            name: Some(ws.to_owned()),
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let plan = r#"{"personas":[{"name":"security"}],"codeReview":true}"#;

        start(&env("mine"), REVIEWERS.local, Path::new("/scratch"), plan);
        start(&env("rev"), REVIEWERS.local, Path::new("/scratch"), plan);

        let written: Value =
            serde_json::from_str(&std::fs::read_to_string(path(&meta, "rev")).expect("progress"))
                .expect("json");
        assert_eq!(
            written,
            json!({"dir": "/scratch", "expected": ["security", "code-review"]})
        );
        assert!(!path(&meta, "mine").exists());
    }
}
