use std::path::Path;

use ob_proto::gui::{Apps, LeftOver, RunStatus};
use pretty_assertions::assert_eq;

use super::input;

fn put(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("folder");
    std::fs::write(path, text).expect("write");
}

fn read(root: &Path) -> Apps {
    ob_view::apps::apps(input(&root.join(".overbridge"), root).expect("readable"))
}

#[test]
fn every_checkout_lists_its_apps_and_a_broken_config_says_why() {
    let dir = tempfile::tempdir().expect("tmp");
    let root = dir.path();
    let config = "apps:\n  - { id: site, label: Site, dir: client, start: serve }\n";

    put(
        &root.join(".overbridge/state.json"),
        r#"{"version":1,"workspaces":{"w1":{"repos":{"web":{},"broken":{}}},"review-7":{"review":{},"repos":{"web":{}}}}}"#,
    );
    put(&root.join("w1/web/overbridge.yml"), config);
    put(&root.join("w1/broken/overbridge.yml"), "apps: [\n");
    put(&root.join("review-7/web/overbridge.yml"), config);
    put(&root.join("@explore/web/overbridge.yml"), config);
    put(
        &root.join("w1/.overbridge/apps/web/site.json"),
        &format!(
            r#"{{"pid":{},"port":4100,"startedAt":1}}"#,
            std::process::id()
        ),
    );
    put(
        &root.join("w1/.overbridge/apps/web/@browser.json"),
        r#"{"pid":2,"startedAt":1}"#,
    );

    let apps = read(root);
    let rows: Vec<_> = apps
        .rows
        .iter()
        .map(|row| {
            (
                row.owner.as_str(),
                row.id.as_str(),
                row.status,
                row.url.as_deref(),
            )
        })
        .collect();

    assert_eq!(
        rows,
        [
            (
                "w1",
                "site",
                RunStatus::Running,
                Some("http://localhost:4100")
            ),
            ("main", "site", RunStatus::Stopped, None),
        ]
    );
    assert_eq!(
        apps.rows[0].dir,
        root.join("w1/web/client").to_string_lossy()
    );
    assert_eq!(
        apps.rows[0].log,
        root.join("w1/.overbridge/apps/web/site.log")
            .to_string_lossy()
    );
    assert_eq!(apps.problems.len(), 1);
    assert_eq!(apps.problems[0].repo, "broken");
    assert!(apps.problems[0].reason.contains("overbridge.yml"));
}

#[test]
fn a_live_app_is_left_over_when_its_owner_is_gone_or_finished() {
    let dir = tempfile::tempdir().expect("tmp");
    let root = dir.path();
    let config =
        "apps:\n  - { id: site, dir: ., start: serve, ports: [], open: false, when: always }\n";
    let live = format!(r#"{{"pid":{},"port":4100}}"#, std::process::id());

    put(
        &root.join(".overbridge/state.json"),
        r#"{"version":1,"workspaces":{
            "busy":{"repos":{"web":{}}},
            "cleanup":{"cleanup":{},"repos":{"web":{}}},
            "merged":{"removalBlocked":"merged-unsaved","repos":{"web":{}}},
            "marked":{"markedForRemoval":{},"repos":{"web":{}}},
            "iced":{"cleanup":{},"iceboxed":{},"repos":{"web":{}}}
        }}"#,
    );
    for ws in [
        "busy", "cleanup", "merged", "marked", "iced", "gone", "held",
    ] {
        put(&root.join(ws).join("web/overbridge.yml"), config);
        put(&root.join(ws).join(".overbridge/apps/web/site.json"), &live);
    }
    std::fs::remove_dir_all(root.join("gone/web")).expect("gone");
    put(&root.join("held/web/.git"), "gitdir: elsewhere");
    put(
        &root.join("gone/.overbridge/apps/web/dead.json"),
        r#"{"pid":999999999}"#,
    );
    put(&root.join("gone/.overbridge/apps/web/@browser.json"), &live);

    let found: Vec<_> = read(root)
        .rows
        .into_iter()
        .map(|row| (row.workspace, row.id, row.left_over))
        .collect();
    let found: Vec<_> = found
        .iter()
        .map(|(ws, id, why)| (ws.as_str(), id.as_str(), *why))
        .collect();

    assert_eq!(
        found,
        [
            ("busy", "site", None),
            ("cleanup", "site", Some(LeftOver::Finished)),
            ("merged", "site", Some(LeftOver::Finished)),
            ("marked", "site", Some(LeftOver::Finished)),
            ("iced", "site", None),
            ("gone", "site", Some(LeftOver::Gone)),
        ]
    );
}
