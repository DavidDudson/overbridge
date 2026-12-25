use std::fs;
use std::path::Path;

#[must_use]
pub fn is_read_only(file: &Path) -> bool {
    let Ok(target) = fs::canonicalize(file) else {
        return false;
    };
    [Some(target.as_path()), target.parent()]
        .into_iter()
        .flatten()
        .any(|path| fs::metadata(path).is_ok_and(|meta| meta.permissions().readonly()))
}
