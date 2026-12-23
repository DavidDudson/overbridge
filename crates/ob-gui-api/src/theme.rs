use std::collections::BTreeMap;
use std::fmt;

/// An opaque colour, 8 bits a channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rgb(u32);

const CHANNEL_SHIFT_RED: u32 = 16;
const CHANNEL_SHIFT_GREEN: u32 = 8;
const MASK: u32 = 0x00ff_ffff;
const HEX_DIGITS: usize = 6;

impl Rgb {
    /// From `0xRRGGBB`; bits above the 24th are dropped.
    #[must_use]
    pub const fn from_hex(hex: u32) -> Self {
        Self(hex & MASK)
    }

    /// As `0xRRGGBB`.
    #[must_use]
    pub const fn hex(self) -> u32 {
        self.0
    }

    /// Reads `#rrggbb` (the `#` is optional, any letter case).
    ///
    /// # Errors
    /// [`ThemeError::BadColor`] when `text` is not six hex digits.
    pub fn parse(text: &str) -> Result<Self, ThemeError> {
        let digits = text.strip_prefix('#').unwrap_or(text);
        let valid =
            digits.len() == HEX_DIGITS && digits.chars().all(|digit| digit.is_ascii_hexdigit());
        let value = if valid {
            u32::from_str_radix(digits, 16).ok()
        } else {
            None
        };
        value
            .map(Self::from_hex)
            .ok_or_else(|| ThemeError::BadColor(text.to_owned()))
    }

    fn channel(self, shift: u32) -> u8 {
        u8::try_from(self.0.checked_shr(shift).unwrap_or(0) & 0xff).unwrap_or(0)
    }

    /// WCAG relative luminance, 0 (black) to 1 (white).
    fn luminance(self) -> f64 {
        let linear = |channel: u8| {
            let unit = f64::from(channel) / 255.0;
            if unit <= 0.039_28 {
                unit / 12.92
            } else {
                ((unit + 0.055) / 1.055).powf(2.4)
            }
        };
        let red = linear(self.channel(CHANNEL_SHIFT_RED));
        let green = linear(self.channel(CHANNEL_SHIFT_GREEN));
        let blue = linear(self.channel(0));
        0.0722_f64.mul_add(blue, 0.2126_f64.mul_add(red, 0.7152 * green))
    }

    /// WCAG contrast ratio against `other`, 1 (identical) to 21 (black on white).
    #[must_use]
    pub fn contrast(self, other: Self) -> f64 {
        let (first, second) = (self.luminance(), other.luminance());
        (first.max(second) + 0.05) / (first.min(second) + 0.05)
    }
}

/// Why a theme change was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThemeError {
    /// Not a colour of the form `#rrggbb`.
    BadColor(String),
    /// Not the name of a [`Token`].
    UnknownToken(String),
}

impl fmt::Display for ThemeError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadColor(text) => write!(out, "'{text}' is not a colour like #2b2b2b"),
            Self::UnknownToken(name) => write!(out, "'{name}' is not a theme token"),
        }
    }
}

impl std::error::Error for ThemeError {}

/// A named colour slot. Panes ask the theme for a token, never for a literal colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Token {
    /// Every background: panes, sidebar, bars, popups.
    Deck,
    /// The ground under the pointer, and nowhere else.
    Hull,
    /// Lines between panes, rows and sections. Decorative.
    Line,
    /// Outlines of buttons, fields and popups.
    Edge,
    /// Default text.
    Ink,
    /// Titles, values and labels on fills.
    InkBright,
    /// Ids, times, metadata and removed lines.
    InkMuted,
    /// The fill of the one default action.
    Primary,
    /// The selected row.
    Selected,
    /// The focus ring, the active edge and links.
    Focus,
    /// The mark of where typing goes: the prompt and the caret.
    Signal,
    /// Needs a decision from you.
    StatusAttention,
    /// Broken: CI, conflict, stuck. Also lines removed.
    StatusFailed,
    /// A stage in progress.
    StatusRunning,
    /// A stage finished, and lines added.
    StatusDone,
    /// Ready to merge.
    StageMergeable,
    /// Merged.
    StageMerged,
    /// Behind script lines that reach outside the worktree.
    AttentionGround,
    /// Behind an error message.
    FailedGround,
    /// An added line's background.
    DiffAdded,
    /// The changed words of an added line.
    DiffChanged,
    /// Keywords in a diff or file.
    SyntaxKeyword,
    /// String literals.
    SyntaxString,
    /// Number literals.
    SyntaxNumber,
    /// Comments.
    SyntaxComment,
    /// Function names.
    SyntaxFunction,
    /// Type names.
    SyntaxType,
    /// Constants and enum members.
    SyntaxConstant,
    /// Attributes and annotations.
    SyntaxAttribute,
    /// Terminal default text.
    TerminalForeground,
    /// Terminal default background.
    TerminalBackground,
    /// The terminal cursor.
    TerminalCursor,
    /// Selected terminal text.
    TerminalSelection,
    /// One of the 16 ANSI colours, 0 to 15 (0 to 7 normal, 8 to 15 bright).
    Ansi(u8),
}

/// The ANSI colours a terminal pane maps.
const ANSI_COUNT: u8 = 16;

const NAMED: [(Token, &str); 33] = [
    (Token::Deck, "deck"),
    (Token::Hull, "hull"),
    (Token::Line, "line"),
    (Token::Edge, "edge"),
    (Token::Ink, "ink"),
    (Token::InkBright, "ink_bright"),
    (Token::InkMuted, "ink_muted"),
    (Token::Primary, "primary"),
    (Token::Selected, "selected"),
    (Token::Focus, "focus"),
    (Token::Signal, "signal"),
    (Token::StatusAttention, "status_attention"),
    (Token::StatusFailed, "status_failed"),
    (Token::StatusRunning, "status_running"),
    (Token::StatusDone, "status_done"),
    (Token::StageMergeable, "stage_mergeable"),
    (Token::StageMerged, "stage_merged"),
    (Token::AttentionGround, "attention_ground"),
    (Token::FailedGround, "failed_ground"),
    (Token::DiffAdded, "diff_added"),
    (Token::DiffChanged, "diff_changed"),
    (Token::SyntaxKeyword, "syntax_keyword"),
    (Token::SyntaxString, "syntax_string"),
    (Token::SyntaxNumber, "syntax_number"),
    (Token::SyntaxComment, "syntax_comment"),
    (Token::SyntaxFunction, "syntax_function"),
    (Token::SyntaxType, "syntax_type"),
    (Token::SyntaxConstant, "syntax_constant"),
    (Token::SyntaxAttribute, "syntax_attribute"),
    (Token::TerminalForeground, "terminal_foreground"),
    (Token::TerminalBackground, "terminal_background"),
    (Token::TerminalCursor, "terminal_cursor"),
    (Token::TerminalSelection, "terminal_selection"),
];

impl Token {
    /// Every token, the 16 ANSI colours last.
    pub fn all() -> impl Iterator<Item = Self> {
        NAMED
            .iter()
            .map(|(token, _)| *token)
            .chain((0..ANSI_COUNT).map(Self::Ansi))
    }

    /// The `snake_case` name a theme file uses (`ansi_3` for `Ansi(3)`).
    #[must_use]
    pub fn name(self) -> String {
        if let Self::Ansi(index) = self {
            return format!("ansi_{index}");
        }
        NAMED
            .iter()
            .find(|(token, _)| *token == self)
            .map_or_else(String::new, |(_, name)| (*name).to_owned())
    }

    /// The token a theme file's `name` stands for.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::all().find(|token| token.name() == name)
    }
}

/// The colour of every [`Token`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    colors: BTreeMap<Token, Rgb>,
}

/// Darcula, in the order of [`Token::all`]: the design artboard's greys, blues and statuses, syntax and ANSI from the `JetBrains`
/// scheme. `status_running` is lighter than the artboard's `#3f7cbc`, which is under the contrast floor on `hull`.
const DARCULA: [u32; 49] = [
    0x002b_2b2b, // deck
    0x003c_3f41, // hull
    0x0050_5050, // line
    0x0094_9799, // edge
    0x00bb_bbbb, // ink
    0x00df_e1e5, // ink_bright
    0x00aa_adb0, // ink_muted
    0x0036_5880, // primary
    0x0011_3a5c, // selected
    0x0058_9df6, // focus
    0x00cc_7832, // signal
    0x00ff_c66d, // status_attention
    0x00ff_9a96, // status_failed
    0x008a_b4d6, // status_running
    0x0098_bd80, // status_done
    0x0098_bd80, // stage_mergeable
    0x00c3_a6d8, // stage_merged
    0x0052_503a, // attention_ground
    0x0045_302b, // failed_ground
    0x0029_4436, // diff_added
    0x0038_5570, // diff_changed
    0x00cc_7832, // syntax_keyword
    0x006a_8759, // syntax_string
    0x0068_97bb, // syntax_number
    0x0080_8080, // syntax_comment
    0x00ff_c66d, // syntax_function
    0x00a9_b7c6, // syntax_type
    0x0098_76aa, // syntax_constant
    0x00bb_b529, // syntax_attribute
    0x00a9_b7c6, // terminal_foreground
    0x002b_2b2b, // terminal_background
    0x00bb_bbbb, // terminal_cursor
    0x0021_4283, // terminal_selection
    0x003c_3f41, // ansi_0 black
    0x00e0_605d, // ansi_1 red
    0x0062_9755, // ansi_2 green
    0x00bb_b529, // ansi_3 yellow
    0x0068_97bb, // ansi_4 blue
    0x0098_76aa, // ansi_5 magenta
    0x0029_9999, // ansi_6 cyan
    0x00a9_b7c6, // ansi_7 white
    0x0080_8080, // ansi_8 bright black
    0x00ff_6b68, // ansi_9 bright red
    0x00a5_c261, // ansi_10 bright green
    0x00ff_c66d, // ansi_11 bright yellow
    0x0058_9df6, // ansi_12 bright blue
    0x00b4_8ead, // ansi_13 bright magenta
    0x003f_c1c1, // ansi_14 bright cyan
    0x00ff_ffff, // ansi_15 bright white
];

impl Theme {
    /// The built-in Darcula theme.
    #[must_use]
    pub fn darcula() -> Self {
        Self {
            colors: Token::all()
                .zip(DARCULA)
                .map(|(token, hex)| (token, Rgb::from_hex(hex)))
                .collect(),
        }
    }

    /// The colour of `token`.
    #[must_use]
    pub fn color(&self, token: Token) -> Rgb {
        self.colors.get(&token).copied().unwrap_or(Rgb::from_hex(0))
    }

    /// Replaces the colour of the token a theme file calls `name`.
    ///
    /// # Errors
    /// [`ThemeError::UnknownToken`] for a name that is no token, [`ThemeError::BadColor`] for a `colour` that is not `#rrggbb`.
    pub fn set_named(&mut self, name: &str, colour: &str) -> Result<(), ThemeError> {
        let token =
            Token::from_name(name).ok_or_else(|| ThemeError::UnknownToken(name.to_owned()))?;
        let value = Rgb::parse(colour)?;
        self.colors.insert(token, value);
        Ok(())
    }

    /// The pairs of text and surface a theme has to keep readable. ANSI black (0) and bright black (8) are meant to be dark and
    /// are left out.
    #[must_use]
    pub fn contrast_checks() -> Vec<ContrastCheck> {
        let check = |what, text, surface, floor| ContrastCheck {
            what,
            text,
            surface,
            floor,
        };
        let mut checks = vec![
            check("link", Token::Focus, Token::Deck, 4.5),
            check("error block", Token::StatusFailed, Token::FailedGround, 4.5),
            check(
                "terminal text",
                Token::TerminalForeground,
                Token::TerminalBackground,
                4.5,
            ),
            check("prompt mark", Token::Signal, Token::Deck, 3.0),
        ];
        for surface in [Token::Deck, Token::Hull, Token::Selected] {
            for text in [Token::Ink, Token::InkBright, Token::InkMuted] {
                checks.push(check("text", text, surface, 4.5));
            }
            for text in [
                Token::StatusAttention,
                Token::StatusFailed,
                Token::StatusRunning,
                Token::StatusDone,
                Token::StageMergeable,
                Token::StageMerged,
            ] {
                checks.push(check("status", text, surface, 4.5));
            }
        }
        for surface in [
            Token::Primary,
            Token::AttentionGround,
            Token::FailedGround,
            Token::DiffAdded,
            Token::DiffChanged,
        ] {
            checks.push(check("label on a fill", Token::InkBright, surface, 4.5));
        }
        checks.push(check("diff sign", Token::InkMuted, Token::DiffAdded, 4.5));
        for surface in [Token::Deck, Token::Hull] {
            for outline in [Token::Edge, Token::Focus] {
                checks.push(check("outline", outline, surface, 3.0));
            }
        }
        for token in [
            Token::SyntaxKeyword,
            Token::SyntaxString,
            Token::SyntaxNumber,
            Token::SyntaxComment,
            Token::SyntaxFunction,
            Token::SyntaxType,
            Token::SyntaxConstant,
            Token::SyntaxAttribute,
        ] {
            checks.push(check("syntax", token, Token::Deck, 3.0));
        }
        for index in (1..ANSI_COUNT).filter(|index| *index != 8) {
            checks.push(check(
                "ansi",
                Token::Ansi(index),
                Token::TerminalBackground,
                3.0,
            ));
        }

        checks
    }

    /// The contrast ratio of `check`'s text on its surface in this theme.
    #[must_use]
    pub fn ratio(&self, check: &ContrastCheck) -> f64 {
        self.color(check.text).contrast(self.color(check.surface))
    }
}

/// A text colour that has to stay readable on the surface it is drawn on.
///
/// The floor is 4.5:1 for text, statuses, diffs and terminal text and 3:1 for outlines, the prompt mark, syntax and ANSI colours.
/// The gallery lists these and a test holds the built-in theme to them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContrastCheck {
    /// What is drawn.
    pub what: &'static str,
    /// The text colour.
    pub text: Token,
    /// The surface under it.
    pub surface: Token,
    /// The least contrast ratio it may have.
    pub floor: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn darcula(token: Token) -> Rgb {
        Theme::darcula().color(token)
    }

    #[test]
    fn every_token_has_one_unique_name_that_reads_back() {
        let tokens: Vec<Token> = Token::all().collect();
        let mut names: Vec<String> = tokens.iter().map(|token| token.name()).collect();
        assert_eq!(tokens.len(), DARCULA.len());
        for token in &tokens {
            assert_eq!(Token::from_name(&token.name()), Some(*token));
        }
        names.sort();
        names.dedup();
        assert_eq!(names.len(), tokens.len(), "two tokens share a name");
    }

    #[test]
    fn the_sixteen_ansi_colours_are_distinct() {
        let mut seen: Vec<Rgb> = (0..ANSI_COUNT)
            .map(|index| darcula(Token::Ansi(index)))
            .collect();
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), usize::from(ANSI_COUNT));
    }

    #[test]
    fn text_stays_readable_on_the_surface_it_is_drawn_on() {
        let theme = Theme::darcula();
        for check in Theme::contrast_checks() {
            let ratio = theme.ratio(&check);
            assert!(
                ratio >= check.floor,
                "{} ({:?} on {:?}) is {ratio:.2}:1, below {}:1",
                check.what,
                check.text,
                check.surface,
                check.floor
            );
        }
    }

    #[test]
    fn the_floors_cover_every_kind_of_text_and_surface() {
        let checks = Theme::contrast_checks();
        let count = |what: &str| checks.iter().filter(|check| check.what == what).count();

        assert_eq!(
            (
                checks.len(),
                count("text"),
                count("status"),
                count("label on a fill"),
                count("outline"),
                count("syntax"),
                count("ansi")
            ),
            (63, 9, 18, 5, 4, 8, 14)
        );
    }

    #[test]
    fn darcula_takes_the_artboard_values() {
        let cases = [
            (Token::Deck, 0x002b_2b2b),
            (Token::Hull, 0x003c_3f41),
            (Token::Line, 0x0050_5050),
            (Token::Edge, 0x0094_9799),
            (Token::Ink, 0x00bb_bbbb),
            (Token::InkBright, 0x00df_e1e5),
            (Token::InkMuted, 0x00aa_adb0),
            (Token::Primary, 0x0036_5880),
            (Token::Selected, 0x0011_3a5c),
            (Token::Focus, 0x0058_9df6),
            (Token::Signal, 0x00cc_7832),
            (Token::StatusAttention, 0x00ff_c66d),
            (Token::StatusFailed, 0x00ff_9a96),
            (Token::StatusRunning, 0x008a_b4d6),
            (Token::StatusDone, 0x0098_bd80),
            (Token::StageMergeable, 0x0098_bd80),
            (Token::StageMerged, 0x00c3_a6d8),
            (Token::AttentionGround, 0x0052_503a),
            (Token::FailedGround, 0x0045_302b),
            (Token::DiffAdded, 0x0029_4436),
            (Token::DiffChanged, 0x0038_5570),
        ];
        for (token, hex) in cases {
            assert_eq!(darcula(token), Rgb::from_hex(hex), "{token:?}");
        }
    }

    #[test]
    fn contrast_matches_the_wcag_extremes() {
        let black = Rgb::from_hex(0x0000_0000);
        let white = Rgb::from_hex(0x00ff_ffff);
        assert!((black.contrast(white) - 21.0).abs() < 1e-9);
        assert!((white.contrast(white) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn a_theme_file_entry_overrides_one_token_or_is_refused() {
        let mut theme = Theme::darcula();
        assert_eq!(theme.set_named("deck", "#102030"), Ok(()));
        assert_eq!(theme.color(Token::Deck), Rgb::from_hex(0x0010_2030));
        assert_eq!(theme.color(Token::Ink), darcula(Token::Ink), "others stay");
        assert_eq!(
            theme.set_named("dekc", "#102030"),
            Err(ThemeError::UnknownToken("dekc".to_owned()))
        );
        for bad in ["", "#12345", "#1234567", "#12345g", "red"] {
            assert_eq!(
                theme.set_named("line", bad),
                Err(ThemeError::BadColor(bad.to_owned()))
            );
        }
        assert_eq!(
            theme.color(Token::Line),
            darcula(Token::Line),
            "a refused entry changes nothing"
        );
        assert_eq!(Rgb::parse("FFAA00"), Ok(Rgb::from_hex(0x00ff_aa00)));
    }
}
