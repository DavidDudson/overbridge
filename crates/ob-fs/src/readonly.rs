use std::fs;
use std::path::Path;

use rustix::fs::{Access, access};

#[must_use]
pub fn is_read_only(file: &Path) -> bool {
    let Ok(target) = fs::canonicalize(file) else {
        return false;
    };
    [Some(target.as_path()), target.parent()]
        .into_iter()
        .flatten()
        .any(|path| access(path, Access::WRITE_OK).is_err())
}
