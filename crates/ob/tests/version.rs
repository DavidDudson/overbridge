//! `ob --version` reports the workspace version the build carries, never the Nix placeholder.

use std::process::Command;

#[test]
fn the_flag_prints_the_name_and_a_release_version() -> Result<(), std::io::Error> {
    for flag in ["--version", "-V"] {
        let out = Command::new(env!("CARGO_BIN_EXE_ob")).arg(flag).output()?;
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let version = text
            .strip_prefix("overbridge ")
            .and_then(|rest| rest.strip_suffix('\n'));
        let full = version.unwrap_or_default();
        let parts: Vec<&str> = full
            .strip_suffix("-dev")
            .unwrap_or(full)
            .split('.')
            .collect();

        assert_eq!(out.status.code(), Some(0), "{flag}: {text:?}");
        assert!(
            parts.len() == 3
                && parts.iter().all(|part| part.parse::<u64>().is_ok())
                && version != Some("0.0.0"),
            "{flag}: {text:?}"
        );
    }

    Ok(())
}
