//! The on-disk primitives the TypeScript code and the Rust port share, so both can write one file at once.
//!
//! Every function follows the TypeScript protocol byte for byte: `lock` is `withState`'s `wx` lock file,
//! `atomic` is `writeState`'s temp file and rename, `jsonl` is `appendFileSync` of whole lines, `stamp` is
//! `cachedRead`'s mtime/inode/size cache, and `meta` is `metaDir()`.

mod atomic;
mod cast;
mod error;
pub mod inbox;
mod jsonl;
mod lock;
mod meta;
mod stamp;

pub use atomic::{
    UpdateError, move_path, read_json, update_json, update_json_then, write_atomic,
    write_atomic_mode, write_json,
};
pub use cast::{
    f64_from_i64, f64_from_u64, f64_from_usize, i64_from_f64, u32_from_f64, u64_from_f64,
    usize_from_f64,
};
pub use error::{FsError, LockError};
pub use jsonl::{append, read};
pub use lock::{LockPolicy, Pace, StateLock, SystemPace};
pub use meta::{MetaDir, resolve_root};
pub use stamp::{ReadCache, Stamp};
