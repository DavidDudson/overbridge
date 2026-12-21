//! A `log` sink on stderr. GPUI reports a failed adapter, surface or swapchain through `log`, which is silent with no logger,
//! so a window that cannot paint printed nothing. Warnings and errors always show; `OB_GUI_LOG=info|debug|trace` shows more.

use std::io::Write as _;

use log::{Level, Log, Metadata, Record};

struct Stderr(Level);

impl Log for Stderr {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= self.0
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
