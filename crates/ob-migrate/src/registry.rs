use crate::{Migration, unread_keys};

/// Oldest first. Add a migration as a row here; never reorder, rename or delete one.
pub const MIGRATIONS: &[Migration] = &[Migration {
    id: "unread-config-keys",
    summary: "drop config keys nothing reads",
    guide: "https://daviddudson.github.io/overbridge/migrations/config-keys/",
    gated: true,
    plan: unread_keys::plan,
}];
