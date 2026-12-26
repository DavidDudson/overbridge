//! The long-lived processes and their builds, in the order they are listed.

use ob_proto::gui::{Component, Components};

#[must_use]
pub fn components(server: Component, mcp: Vec<Component>, holders: Vec<Component>) -> Components {
    Components {
        server,
        mcp: by_name(mcp),
        holders: by_name(holders),
    }
}

fn by_name(mut rows: Vec<Component>) -> Vec<Component> {
    rows.sort_by(|left, right| left.name.cmp(&right.name));
    rows
}
