//! A `log` sink on stderr. GPUI reports a failed adapter, surface or swapchain through `log`, which is silent with no logger,
//! so a window that cannot paint printed nothing. Warnings and errors always show; `OB_GUI_LOG=info|debug|trace` shows more.

use std::io::Write as _;

use log::{Level, Log, Metadata, Record};

struct Stderr(Level);

impl Log for Stderr {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= self.0.min(quiet_ceiling(metadata.target()))
    }

    fn log(&self, record: &Record<'_>) {
        if self.enabled(record.metadata()) {
            writeln!(
                std::io::stderr(),
                "ob-gui: {} {}: {}",
                record.level(),
                record.target(),
                record.args()
            )
            .unwrap_or_default();
        }
    }

    fn flush(&self) {}
}

/// Dependencies whose warnings are about optional services (the D-Bus settings portal is absent without a desktop
/// session) show only at `OB_GUI_LOG=debug`; their errors still show.
fn quiet_ceiling(target: &str) -> Level {
    if target == "zbus" || target.starts_with("zbus::") {
        Level::Error
    } else {
        Level::Trace
    }
}

/// The level `OB_GUI_LOG` names; warnings when it is unset or not a level.
pub(crate) fn level_of(text: Option<&str>) -> Level {
    text.and_then(|name| name.parse().ok())
        .unwrap_or(Level::Warn)
}

/// Installs the sink; a second call is ignored.
pub(crate) fn init(text: Option<&str>) {
    let level = level_of(text);
    if log::set_boxed_logger(Box::new(Stderr(level))).is_ok() {
        log::set_max_level(level.to_level_filter());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zbus_warnings_are_quiet_and_other_targets_are_not() {
        let sink = Stderr(Level::Warn);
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
