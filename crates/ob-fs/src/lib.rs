//! On-disk primitives for files several processes, older releases included, write at once.
//! The files stay byte-compatible with what those releases wrote.

mod armada_items;
pub mod armada_priority;
mod atomic;
pub mod capacity;
mod cast;
mod claude;
pub mod closeness;
mod drafts;
mod error;
mod gitdir;
pub mod gui_focus;
mod hex;
pub mod inbox;
mod jsonl;
pub mod liveness;
mod lock;
pub mod login;
mod meta;
pub mod outcome;
pub mod owed;
pub mod planning;
mod progress;
mod readonly;
mod rolling;
mod shared;
mod stamp;
mod trim;

pub use armada_items::armada_items;
pub use atomic::{
    UpdateError, move_path, read_json, update_json, update_json_then, write_atomic,
    write_atomic_mode, write_json,
};
pub use cast::{
    f64_from_i64, f64_from_u64, f64_from_usize, i64_from_f64, u32_from_f64, u64_from_f64,
    usize_from_f64,
};
pub use claude::{claude_project_folder, own_claude_projects};
pub use drafts::{DRAFT_HOLD, has_pr_draft, has_workspace_draft};
pub use error::{FsError, LockError};
pub use gitdir::{bare_head_branch, git_index_path};
pub use hex::hex;
pub use jsonl::{append, read};
pub use lock::{LockPolicy, Pace, StateLock, SystemPace, set_stale_aside};
pub use meta::{MetaDir, find_root, resolve_root};
pub use progress::update_progress;
pub use readonly::is_read_only;
pub use rolling::{FILE_MAX_BYTES, FILES_KEPT, RollingLog};
pub use shared::{link_target, write_shared};
pub use stamp::{ReadCache, Stamp};
pub use trim::{Trimmed, cut_to_newest_half, trimmed};
