//! The editor a user edit opens (`editorCommand` and `openEditor` in `src/change-proposal-apply.ts`).

use std::path::Path;
use std::process::Command;

/// The command that opens `abs` at `line` and waits until the user is done, none when no editor is set.
///
/// `OVERBRIDGE_IDE` (the editor the top panel's button uses) first, then `VISUAL` and `EDITOR`; a terminal editor takes `+line`, a graphical one its own `--wait`.
#[must_use]
pub(crate) fn editor_command(
    get: &dyn Fn(&str) -> Option<String>,
    abs: &str,
    line: u64,
) -> Option<Vec<String>> {
    let ide = get("OVERBRIDGE_IDE").map(|value| value.trim().to_owned());

    match ide.as_deref() {
        Some("vscode") => {
            return Some(vec![
                "code".to_owned(),
                "--wait".to_owned(),
                "--goto".to_owned(),
                format!("{abs}:{line}"),
            ]);
        }
        Some("zed") => {
            return Some(vec![
                "zed".to_owned(),
                "--wait".to_owned(),
                format!("{abs}:{line}"),
            ]);
        }
        _ => {}
    }

    let configured = get("VISUAL")
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .or_else(|| get("EDITOR").map(|value| value.trim().to_owned()))?;
    let mut words = configured.split_whitespace().map(str::to_owned);
    let head = words.next()?;
    let lead: Vec<String> = words.collect();
    let name = head.rsplit('/').next().unwrap_or(&head).to_owned();
    let mut command = vec![head];

    command.extend(lead);

    if ["code", "codium", "cursor"].contains(&name.as_str()) {
        command.extend([
            "--wait".to_owned(),
            "--goto".to_owned(),
            format!("{abs}:{line}"),
        ]);
    } else if name == "zed" {
        command.extend(["--wait".to_owned(), format!("{abs}:{line}")]);
    } else {
        command.extend([format!("+{line}"), abs.to_owned()]);
    }

    Some(command)
}

/// Opens the editor at the change; the error message when there is no editor or it failed. The caller has handed the terminal over.
#[must_use]
pub(crate) fn open_editor(abs: &Path, line: u64) -> Option<String> {
    let get = |key: &str| std::env::var(key).ok();
    let Some(command) = editor_command(&get, &abs.to_string_lossy(), line) else {
        return Some("no editor: set $VISUAL or $EDITOR".to_owned());
    };
    let (program, args) = command.split_first()?;

    match Command::new(program).args(args).status() {
        Ok(done) if done.success() => None,
        Ok(done) => Some(format!(
            "{program} exited with {}",
            done.code()
                .map_or_else(|| "a signal".to_owned(), |code| code.to_string())
        )),
        Err(error) => Some(format!("{program}: {error}")),
    }
}
