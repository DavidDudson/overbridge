//! Builders for the tests.

use crate::{Armada, Item, Mode, Status};

/// Items of the repo `app`, each with the ids it waits on.
pub(crate) fn armada(mode: Mode, items: &[(&str, &[&str])]) -> Armada {
    Armada {
        name: "fleet".to_owned(),
        mode,
        paused: false,
        pauses: 0,
        focus: None,
        at_once: None,
        priority: None,
        created_at: None,
        closed_at: None,
        workspaces: std::collections::BTreeSet::new(),
        items: items
            .iter()
            .map(|(id, after)| Item {
                repo: "app".to_owned(),
                id: (*id).to_owned(),
                after: after.iter().map(|other| format!("app#{other}")).collect(),
                ..Item::default()
            })
            .collect(),
    }
}

/// Put item `id` in `status`, with the workspace, branch and PR that status implies.
pub(crate) fn put(armada: &mut Armada, id: &str, status: Status) {
    let Some(item) = armada.item_mut(&format!("app#{id}")) else {
        return;
    };

    item.status = status;
    if status != Status::Pending {
        item.workspace = Some(format!("ws-{id}"));
        item.branch = Some(format!("b{id}"));
    }
    if matches!(status, Status::PrOpen | Status::Merged) {
        item.pr = id.parse().ok();
        item.tip = Some(format!("t{id}"));
    }
}
