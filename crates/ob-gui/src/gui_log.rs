//! The GUI's log. GPUI reports a failed adapter, surface or swapchain through `log`, so without this sink a window that
//! cannot paint prints nothing. Warnings and errors always show on stderr; `OB_GUI_LOG=info|debug|trace` shows more.
//!
//! Warnings, errors and panics also go to `<meta>/logs/gui.<pid>.<seq>.log`, whatever `OB_GUI_LOG` says. That file holds
//! no prompt or terminal text: terminal emulator records are left out, and a panic keeps its message only when the message
//! is a literal in the source, since a formatted one can quote the text it failed on.

use std::io::Write as _;
use std::panic::PanicHookInfo;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use jiff::Timestamp;
use log::{Level, Log, Metadata, Record};
use ob_fs::RollingLog;
use serde_json::json;

const COMPONENT: &str = "gui";

/// The longest message a line keeps.
const MESSAGE_MAX: usize = 500;

/// Crates that parse terminal output, so their records can quote it.
const TERMINAL: &[&str] = &["alacritty_terminal", "vte"];

#[derive(Clone)]
struct File {
    log: Arc<Mutex<RollingLog>>,
    pid: u32,
    build: String,
}

impl File {
    fn new(dir: &Path, pid: u32, build: String) -> Self {
        Self {
            log: Arc::new(Mutex::new(RollingLog::new(dir, COMPONENT, pid))),
            pid,
            build,
        }
    }

    fn write(&self, level: Level, message: &str) {
        let line = json!({
            "ts": Timestamp::now().to_string(),
            "level": level.as_str().to_ascii_lowercase(),
            "component": COMPONENT,
            "pid": self.pid,
            "session": self.pid.to_string(),
            "build": self.build,
            "msg": message.chars().take(MESSAGE_MAX).collect::<String>(),
        })
        .to_string();

        self.log
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .append(&line);
    }
}

struct Sink {
    stderr: Level,
    file: File,
}

impl Log for Sink {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level()
            <= self
                .stderr
                .max(Level::Warn)
                .min(quiet_ceiling(metadata.target()))
    }

    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let (level, target) = (record.level(), record.target());
        if level <= self.stderr {
            writeln!(
                std::io::stderr(),
                "ob-gui: {level} {target}: {}",
                record.args()
            )
            .unwrap_or_default();
        }
        if level <= Level::Warn && !quotes_terminal(target) {
            self.file
                .write(level, &format!("{target}: {}", record.args()));
        }
    }

    fn flush(&self) {}
}

fn is_crate(target: &str, name: &str) -> bool {
    target
        .strip_prefix(name)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
}

fn quotes_terminal(target: &str) -> bool {
    TERMINAL.iter().any(|name| is_crate(target, name))
}

/// Caps the level of some dependencies: their warnings are about optional services (the D-Bus settings portal is absent without a desktop session), so they show
/// only at `OB_GUI_LOG=debug`; errors still show.
fn quiet_ceiling(target: &str) -> Level {
    if is_crate(target, "zbus") {
        Level::Error
    } else {
        Level::Trace
    }
}

fn panic_message(info: &PanicHookInfo<'_>) -> String {
    let at = info
        .location()
        .map_or_else(|| "an unknown place".to_owned(), ToString::to_string);

    info.payload().downcast_ref::<&'static str>().map_or_else(
        || format!("panic at {at}"),
        |literal| format!("panic at {at}: {literal}"),
    )
}

/// Warnings when unset or not a level.
pub(crate) fn level_of(text: Option<&str>) -> Level {
    text.and_then(|name| name.parse().ok())
        .unwrap_or(Level::Warn)
}

/// Install the logger and the panic hook, writing under `dir`. A second call is ignored.
pub(crate) fn init(text: Option<&str>, dir: &Path, build: String) {
    let stderr = level_of(text);
    let file = File::new(dir, std::process::id(), build);
    let sink = Sink {
        stderr,
        file: file.clone(),
    };
    if log::set_boxed_logger(Box::new(sink)).is_err() {
        return;
    }
    log::set_max_level(stderr.max(Level::Warn).to_level_filter());
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        file.write(Level::Error, &panic_message(info));
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    const PID: u32 = 7;

    fn sink(dir: &Path, stderr: Level) -> Sink {
        Sink {
            stderr,
            file: File::new(dir, PID, "b1".to_owned()),
        }
    }

    fn kept(dir: &Path) -> Vec<(String, String)> {
        std::fs::read_to_string(dir.join("gui.7.1.log"))
            .unwrap_or_default()
            .lines()
            .map(|line| {
                let row: serde_json::Value = serde_json::from_str(line).expect("json");
                let field = |key: &str| row[key].as_str().unwrap_or_default().to_owned();
                (field("level"), field("msg"))
            })
            .collect()
    }

    #[test]
    fn the_file_keeps_warnings_and_errors_and_no_terminal_records() {
        let dir = tempfile::tempdir().expect("tempdir");
        let sink = sink(dir.path(), Level::Error);

        for (level, target, text) in [
            (Level::Info, "gpui", "hello"),
            (Level::Warn, "gpui::window", "no surface"),
            (Level::Warn, "zbus::proxy", "no portal"),
            (Level::Warn, "alacritty_terminal::term", "typed text"),
            (Level::Error, "vte", "typed text"),
            (Level::Error, "gpui", "lost"),
        ] {
            sink.log(
                &Record::builder()
                    .level(level)
                    .target(target)
                    .args(format_args!("{text}"))
                    .build(),
            );
        }

        assert_eq!(
            kept(dir.path()),
            [
                ("warn".to_owned(), "gpui::window: no surface".to_owned()),
                ("error".to_owned(), "gpui: lost".to_owned()),
            ]
        );
    }

    #[test]
    fn a_panic_line_keeps_a_literal_message_and_drops_a_formatted_one() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let into = Arc::clone(&seen);
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            into.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(panic_message(info));
        }));
        let typed = String::from("typed text");

        let literal = std::panic::catch_unwind(|| std::panic::panic_any("no window"));
        let formatted = std::panic::catch_unwind(move || std::panic::panic_any(typed));
        std::panic::set_hook(previous);

        assert!(literal.is_err() && formatted.is_err());
        let seen = std::mem::take(&mut *seen.lock().unwrap_or_else(PoisonError::into_inner));
        let messages: Vec<&str> = seen
            .iter()
            .filter(|message| message.contains("gui_log.rs"))
            .filter_map(|message| message.rsplit_once(": "))
            .map(|(_, tail)| tail)
            .collect();
        assert_eq!(messages.first(), Some(&"no window"));
        assert!(!seen.iter().any(|message| message.contains("typed text")));
    }

    #[test]
    fn zbus_warnings_are_quiet_and_other_targets_are_not() {
        let dir = tempfile::tempdir().expect("tempdir");
        let sink = sink(dir.path(), Level::Warn);
        let enabled =
            |level, target| sink.enabled(&Metadata::builder().level(level).target(target).build());

        assert_eq!(
            [
                enabled(Level::Warn, "zbus::proxy"),
                enabled(Level::Error, "zbus::proxy"),
                enabled(Level::Warn, "gpui::text_system"),
            ],
            [false, true, true]
        );
    }

    #[test]
    fn the_level_defaults_to_warn() {
        let cases = [
            (None, Level::Warn),
            (Some("debug"), Level::Debug),
            (Some("TRACE"), Level::Trace),
            (Some("loud"), Level::Warn),
        ];
        for (text, want) in cases {
            assert_eq!(level_of(text), want, "{text:?}");
        }
    }
}
