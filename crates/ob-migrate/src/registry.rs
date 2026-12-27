use crate::{Migration, unread_keys};

/// Oldest first. Add a migration as a row here; never reorder, rename or delete one.
pub const MIGRATIONS: &[Migration] = &[Migration {
    id: "unread-config-keys",
    summary: "drop config keys nothing reads",
    guide: "https://github.com/DavidDudson/overbridge/issues/3071",
    gated: true,
    plan: unread_keys::plan,
}];
