use std::os::unix::process::CommandExt as _;
use std::process::{Command, Stdio};

const FALLBACK: &str = "xdg-terminal-exec";

pub(crate) fn terminal(named: Option<&str>) -> Vec<String> {
    let words: Vec<String> = named
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    if words.is_empty() {
        return vec![FALLBACK.to_owned()];
    }

    words
}

pub(crate) fn detached(argv: &[String], dir: &str) -> Result<(), String> {
    let (program, rest) = argv.split_first().ok_or("no command to start")?;
    let mut child = Command::new(program)
        .args(rest)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|error| format!("{program}: {error}"))?;
    std::thread::spawn(move || child.wait());

    Ok(())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::terminal;

    #[test]
    fn the_named_terminal_wins_over_the_desktop_one() {
        for (named, argv) in [
            (
                Some("kitty --single-instance"),
                vec!["kitty", "--single-instance"],
            ),
            (Some("  "), vec!["xdg-terminal-exec"]),
            (None, vec!["xdg-terminal-exec"]),
        ] {
            assert_eq!(terminal(named), argv, "{named:?}");
        }
    }
}
