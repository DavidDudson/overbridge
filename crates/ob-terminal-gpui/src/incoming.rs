use std::path::PathBuf;

use gpui::{ClipboardEntry, ClipboardItem};
use ob_shellview::shell_quote;
use ob_terminal::{Key, KeyEvent, Modifiers};

use crate::view::TerminalEvent;

fn quoted(paths: &[PathBuf]) -> Option<String> {
    let words: Vec<String> = paths
        .iter()
        .filter_map(|path| path.to_str())
        .filter(|path| !path.is_empty() && !path.contains(char::is_control))
        .map(shell_quote)
        .collect();

    (!words.is_empty()).then(|| words.join(" "))
}

pub(crate) fn of_drop(paths: &[PathBuf]) -> Option<TerminalEvent> {
    quoted(paths).map(|words| TerminalEvent::Paste(format!("{words} ")))
}

pub(crate) fn of_clipboard(item: &ClipboardItem) -> Option<TerminalEvent> {
    let files = item.entries().iter().find_map(|entry| match entry {
        ClipboardEntry::ExternalPaths(files) => Some(files.paths()),
        ClipboardEntry::String(_) | ClipboardEntry::Image(_) => None,
    });
    if let Some(files) = files {
        return quoted(files).map(TerminalEvent::Paste);
    }
    let image = || {
        item.entries()
            .iter()
            .any(|entry| matches!(entry, ClipboardEntry::Image(_)))
            .then(|| TerminalEvent::Key(KeyEvent::press(Key::Char('v')).with(Modifiers::CONTROL)))
    };

    item.text().map(TerminalEvent::Paste).or_else(image)
}

#[cfg(test)]
mod tests {
    use gpui::{ExternalPaths, Image, ImageFormat};
    use pretty_assertions::assert_eq;

    use super::*;

    fn paste(text: &str) -> TerminalEvent {
        TerminalEvent::Paste(text.to_owned())
    }

    #[test]
    fn dropped_paths_are_quoted_and_end_with_a_space() {
        let cases: [(&[&str], _); 7] = [
            (&["/tmp/a.png"], Some(paste("/tmp/a.png "))),
            (&["/tmp/shot 1.png"], Some(paste("'/tmp/shot 1.png' "))),
            (&["/tmp/it's.png"], Some(paste("'/tmp/it'\\''s.png' "))),
            (&["/tmp/a", "/tmp/b c"], Some(paste("/tmp/a '/tmp/b c' "))),
            (&["/tmp/a\nb", "/tmp/c"], Some(paste("/tmp/c "))),
            (&["/tmp/a\nb"], None),
            (&[], None),
        ];
        for (paths, expected) in cases {
            let dropped: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
            assert_eq!(of_drop(&dropped), expected, "{paths:?}");
        }
    }

    #[test]
    fn a_clipboard_gives_its_files_then_its_text_then_control_v_for_an_image() {
        let files = |path: &str| {
            ClipboardEntry::ExternalPaths(ExternalPaths(std::iter::once(path.into()).collect()))
        };
        let text = |text: &str| ClipboardEntry::String(text.to_owned().into());
        let image = || ClipboardEntry::Image(Image::from_bytes(ImageFormat::Png, vec![1]));
        let control_v = Some(TerminalEvent::Key(
            KeyEvent::press(Key::Char('v')).with(Modifiers::CONTROL),
        ));
        let cases = [
            (vec![text("ls -l")], Some(paste("ls -l"))),
            (vec![image()], control_v),
            (vec![image(), text("ls")], Some(paste("ls"))),
            (
                vec![files("/tmp/a b"), text("a b")],
                Some(paste("'/tmp/a b'")),
            ),
            (vec![files("/tmp/a\nb"), text("a\nb")], None),
            (vec![text("")], None),
            (Vec::new(), None),
        ];
        for (entries, expected) in cases {
            let item = ClipboardItem { entries };
            assert_eq!(of_clipboard(&item), expected, "{item:?}");
        }
    }
}
