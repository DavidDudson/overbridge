use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub(crate) fn newest(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with("server.") && name.ends_with(".log")
        })
        .filter_map(|entry| {
            let modified: SystemTime = entry.metadata().ok()?.modified().ok()?;
            Some((modified, entry.path()))
        })
        .max()
        .map(|(_, path)| path)
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::time::{Duration, UNIX_EPOCH};

    use pretty_assertions::assert_eq;

    use super::newest;

    #[test]
    fn the_last_written_server_log_wins_over_other_files() {
        let dir = std::env::temp_dir().join(format!("ob-gui-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        for (name, secs) in [
            ("server.9.0.log", 10),
            ("server.10.0.log", 20),
            ("gui.log", 30),
        ] {
            let file = File::create(dir.join(name)).expect("file");
            file.set_modified(UNIX_EPOCH + Duration::from_secs(secs))
                .expect("mtime");
        }

        let found = newest(&dir);
        std::fs::remove_dir_all(&dir).expect("remove");

        assert_eq!(found, Some(dir.join("server.10.0.log")));
    }
}
