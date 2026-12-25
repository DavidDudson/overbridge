//! A development view; the palette's "Gallery" entry shows it over the window.

use ob_gui_api::metrics::{motion, radius, size, space, text};
use ob_gui_api::{Command, Target, Theme, Token};
use ob_gui_fixture::Scenario;
use ob_gui_views::{Span, ViewLine};

/// Microseconds; 60 Hz.
const FRAME_BUDGET_MICROS: u64 = 16_700;
/// Over the idle hold.
const IDLE_RENDER_LIMIT: u64 = 30;

/// Never reaches a server.
pub(crate) const TOGGLE: &str = "gallery:toggle";

/// Never reaches a server.
const THEME_PREFIX: &str = "theme:";

/// The theme lasts until the window closes.
pub(crate) fn theme_commands() -> Vec<Command> {
    Theme::builtins()
        .map(|(name, title)| Command {
            title: format!("Theme: {title}"),
            target: Target::Button(format!("{THEME_PREFIX}{name}")),
        })
        .collect()
}

pub(crate) fn theme_of(button: &str) -> Option<Theme> {
    button.strip_prefix(THEME_PREFIX).and_then(Theme::builtin)
}

fn themes() -> ViewLine {
    let titles: Vec<&str> = Theme::builtins().map(|(_, title)| title).collect();
    ViewLine::plain(
        format!("palette (ctrl-k) \"Theme: <name>\": {}", titles.join(", ")),
        Token::Ink,
    )
}

/// `#rrggbb`.
fn hex(theme: &Theme, token: Token) -> String {
    format!("#{:06x}", theme.color(token).hex())
}

fn heading(text: &str) -> ViewLine {
    ViewLine::plain(text, Token::InkBright)
}

fn blank() -> ViewLine {
    ViewLine::plain("", Token::Ink)
}

const fn line(spans: Vec<Span>) -> ViewLine {
    ViewLine {
        spans,
        selected: false,
    }
}

fn contrast(theme: &Theme) -> Vec<ViewLine> {
    let checks = Theme::contrast_checks();
    let failing = checks
        .iter()
        .filter(|check| theme.ratio(check) < check.floor)
        .count();
    let mut rows = vec![heading(&format!(
        "Contrast floors (WCAG): {} pass, {failing} fail",
        checks.len().saturating_sub(failing)
    ))];
    for check in &checks {
        let ratio = theme.ratio(check);
        let (verdict, token) = if ratio < check.floor {
            ("FAIL", Token::StatusFailed)
        } else {
            ("pass", Token::StatusDone)
        };
        rows.push(line(vec![
            Span::new(verdict, token),
            Span::new(
                format!("{ratio:5.2}:1 (>= {})", check.floor),
                Token::InkMuted,
            ),
            Span::new(check.what, check.text),
            Span::new(
                format!(
                    "{} on {}",
                    hex(theme, check.text),
                    hex(theme, check.surface)
                ),
                Token::InkMuted,
            ),
        ]));
    }

    rows
}

fn swatches(theme: &Theme) -> Vec<ViewLine> {
    let mut rows = vec![heading("Tokens")];
    rows.extend(Token::all().map(|token| {
        line(vec![
            Span::new("\u{2588}\u{2588}\u{2588}", token),
            Span::new(token.name(), Token::Ink),
            Span::new(hex(theme, token), Token::InkMuted),
        ])
    }));

    rows
}

fn frames(renders: u64, p95_micros: u64) -> Vec<ViewLine> {
    let within = if p95_micros <= FRAME_BUDGET_MICROS {
        Token::StatusDone
    } else {
        Token::StatusFailed
    };

    vec![
        heading("Frames"),
        line(vec![
            Span::new(format!("{renders} renders so far"), Token::Ink),
            Span::new(
                format!("idle renders must stay at {IDLE_RENDER_LIMIT} or fewer"),
                Token::InkMuted,
            ),
        ]),
        line(vec![Span::new(
            format!("build time p95 {p95_micros} \u{b5}s of {FRAME_BUDGET_MICROS} \u{b5}s"),
            within,
        )]),
    ]
}

fn metric_rows() -> Vec<ViewLine> {
    let mut rows = vec![heading("Type")];
    rows.extend(text::ALL.map(|(name, style)| {
        line(vec![
            Span::new(name, Token::Ink),
            Span::new(
                format!(
                    "{:?} {}/{} {}",
                    style.family, style.size, style.line_height, style.weight
                ),
                Token::InkMuted,
            ),
        ])
    }));
    rows.push(heading("Sizes, radii, spacing (px) and motion (ms)"));
    for (group, values) in [
        ("size", size::ALL),
        ("radius", radius::ALL),
        ("space", space::ALL),
        ("motion", motion::ALL),
    ] {
        rows.extend(values.iter().map(|(name, value)| {
            line(vec![
                Span::new(group, Token::Ink),
                Span::new(format!("{} {value}", name.to_lowercase()), Token::InkMuted),
            ])
        }));
    }

    rows
}

/// `stubbed` says whether the scenario entries work.
pub(crate) fn rows(theme: &Theme, stubbed: bool, renders: u64, p95_micros: u64) -> Vec<ViewLine> {
    let mut rows = vec![heading("Gallery (esc closes)"), blank()];
    rows.push(heading("Themes"));
    rows.push(themes());
    rows.push(blank());
    rows.extend(contrast(theme));
    rows.push(blank());
    rows.extend(frames(renders, p95_micros));
    rows.push(blank());
    rows.push(heading("Scenarios"));
    rows.push(ViewLine::plain(
        if stubbed {
            format!(
                "palette (ctrl-k) \"Scenario: <name>\": {}",
                Scenario::names()
            )
        } else {
            "not running on the stub: start with OB_GUI_STUB=<scenario> or --demo".to_owned()
        },
        Token::Ink,
    ));
    rows.push(blank());
    rows.extend(swatches(theme));
    rows.push(blank());
    rows.extend(metric_rows());

    rows
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn texts(rows: &[ViewLine]) -> Vec<String> {
        rows.iter().map(ViewLine::text).collect()
    }

    #[test]
    fn the_built_in_theme_passes_every_floor_and_the_rows_say_so() {
        let rows = rows(&Theme::darcula(), true, 12, 900);
        let texts = texts(&rows);

        assert_eq!(
            texts.first().map(String::as_str),
            Some("Gallery (esc closes)")
        );
        assert!(
            texts
                .iter()
                .any(|row| row == "Contrast floors (WCAG): 66 pass, 0 fail"),
            "{texts:?}"
        );
        assert!(texts.iter().any(|row| row.starts_with("12 renders so far")
            && row.ends_with("idle renders must stay at 30 or fewer")));
        assert!(
            texts
                .iter()
                .any(|row| row == "build time p95 900 \u{b5}s of 16700 \u{b5}s")
        );
    }

    #[test]
    fn a_theme_that_breaks_a_floor_shows_the_failure_in_the_danger_colour() {
        let mut theme = Theme::darcula();
        theme.set_named("focus", "#2c2c2c").expect("a colour");
        let rows = contrast(&theme);
        let first = rows.get(1).expect("the first check");

        assert_eq!(
            rows.first().map(ViewLine::text),
            Some("Contrast floors (WCAG): 60 pass, 6 fail".to_owned())
        );
        assert_eq!(
            first
                .spans
                .first()
                .map(|span| (span.text.as_str(), span.token)),
            Some(("FAIL", Token::StatusFailed))
        );
    }

    #[test]
    fn every_token_has_a_swatch_in_its_own_colour() {
        let rows = swatches(&Theme::darcula());

        assert_eq!(rows.len(), Token::all().count() + 1);
        let sample = rows.get(2).expect("the second token");
        assert_eq!(
            sample.spans.first().map(|span| span.token),
            Some(Token::Hull)
        );
        assert_eq!(
            sample.spans.get(1).map(|span| span.text.as_str()),
            Some("hull")
        );
    }

    #[test]
    fn each_metric_value_has_its_own_row() {
        let texts = texts(&metric_rows());

        assert_eq!(
            texts.iter().filter(|row| row.starts_with("radius")).count(),
            3
        );
    }

    #[test]
    fn each_built_in_theme_has_a_palette_entry_that_draws_it() {
        let entries: Vec<(String, Option<u32>)> = theme_commands()
            .into_iter()
            .map(|command| {
                let Target::Button(key) = command.target else {
                    panic!("a theme entry is a button");
                };
                (
                    command.title,
                    theme_of(&key).map(|theme| theme.color(Token::Deck).hex()),
                )
            })
            .collect();

        assert_eq!(
            entries,
            [
                ("Theme: Darcula".to_owned(), Some(0x002b_2b2b)),
                ("Theme: Daylight".to_owned(), Some(0x00f5_f2e9)),
                ("Theme: High contrast".to_owned(), Some(0x0000_0000)),
            ]
        );
        assert_eq!(theme_of("stub:full"), None);
    }

    #[test]
    fn the_scenarios_line_says_when_the_stub_is_off() {
        let off = texts(&rows(&Theme::darcula(), false, 0, 0));

        assert!(
            off.iter()
                .any(|row| row.starts_with("not running on the stub"))
        );
        assert!(!off.iter().any(|row| row.contains("Scenario: <name>")));
    }
}
