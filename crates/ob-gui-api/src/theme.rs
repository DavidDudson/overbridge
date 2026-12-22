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
    /// The window and pane background.
    Background,
    /// Body text.
    Foreground,
    /// Raised surfaces: sidebar, tab bar, popovers.
    Panel,
    /// A panel row under the pointer.
    PanelHover,
    /// The selected panel row.
    PanelActive,
    /// Dividers and outlines.
    Border,
    /// Quiet fills.
    Muted,
    /// Secondary text.
    MutedForeground,
    /// The brand colour of focus and primary buttons.
    Accent,
    /// Text on the accent.
    AccentForeground,
    /// Selected text.
    Selection,
    /// Links.
    Link,
    /// Done and passing.
    Success,
    /// Needs a look.
    Warning,
    /// Failed and destructive.
    Danger,
    /// Neutral notices.
    Info,
    /// An added line's background.
    DiffAddedBackground,
    /// A removed line's background (a red tint, not the grey `JetBrains` uses: it reads better).
    DiffRemovedBackground,
    /// The changed words of an added line.
    DiffAddedWord,
    /// The changed words of a removed line.
    DiffRemovedWord,
    /// The gutter bar and minimap mark of an added line.
    DiffAddedGutter,
    /// The gutter bar and minimap mark of a removed line.
    DiffRemovedGutter,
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

const NAMED: [(Token, &str); 34] = [
    (Token::Background, "background"),
    (Token::Foreground, "foreground"),
    (Token::Panel, "panel"),
    (Token::PanelHover, "panel_hover"),
    (Token::PanelActive, "panel_active"),
    (Token::Border, "border"),
    (Token::Muted, "muted"),
    (Token::MutedForeground, "muted_foreground"),
    (Token::Accent, "accent"),
    (Token::AccentForeground, "accent_foreground"),
    (Token::Selection, "selection"),
    (Token::Link, "link"),
    (Token::Success, "success"),
    (Token::Warning, "warning"),
    (Token::Danger, "danger"),
    (Token::Info, "info"),
    (Token::DiffAddedBackground, "diff_added_background"),
    (Token::DiffRemovedBackground, "diff_removed_background"),
    (Token::DiffAddedWord, "diff_added_word"),
    (Token::DiffRemovedWord, "diff_removed_word"),
    (Token::DiffAddedGutter, "diff_added_gutter"),
    (Token::DiffRemovedGutter, "diff_removed_gutter"),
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

/// Darcula, in the order of [`Token::all`]: the `JetBrains` greys and blues, ANSI from its console scheme.
const DARCULA: [u32; 50] = [
    0x002b_2b2b, // background
    0x00a9_b7c6, // foreground
    0x003c_3f41, // panel
    0x0032_3232, // panel_hover
    0x000d_293e, // panel_active
    0x0032_3232, // border
    0x003c_3f41, // muted
    0x0080_8080, // muted_foreground
    0x004b_6eaf, // accent
    0x00ff_ffff, // accent_foreground
    0x0021_4283, // selection
    0x0028_7bde, // link
    0x0062_9755, // success
    0x00cc_7832, // warning
    0x00bc_3f3c, // danger
    0x0068_97bb, // info
    0x0029_4436, // diff_added_background
    0x004a_2c2c, // diff_removed_background
    0x003a_6b4a, // diff_added_word
    0x006b_3a3a, // diff_removed_word
    0x0062_9755, // diff_added_gutter
    0x00bc_3f3c, // diff_removed_gutter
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
            check(
                "foreground on background",
                Token::Foreground,
                Token::Background,
                4.5,
            ),
            check(
                "secondary text",
                Token::MutedForeground,
                Token::Background,
                3.0,
            ),
            check(
                "text on accent",
                Token::AccentForeground,
                Token::Accent,
                4.5,
            ),
            check(
                "terminal text",
                Token::TerminalForeground,
                Token::TerminalBackground,
                4.5,
            ),
            check(
                "added line",
                Token::Foreground,
                Token::DiffAddedBackground,
                4.5,
            ),
            check(
                "removed line",
                Token::Foreground,
                Token::DiffRemovedBackground,
                4.5,
            ),
            check("added words", Token::Foreground, Token::DiffAddedWord, 3.0),
            check(
                "removed words",
                Token::Foreground,
                Token::DiffRemovedWord,
                3.0,
            ),
        ];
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
            checks.push(check("syntax", token, Token::Background, 3.0));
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
/// The floor is 4.5:1 for body, diff and terminal text and 3:1 for secondary text, syntax, word marks and ANSI colours. The gallery
/// lists these and a test holds the built-in theme to them.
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
    fn the_floors_cover_text_diffs_syntax_and_fifteen_ansi_colours() {
        let checks = Theme::contrast_checks();
        let count = |what: &str| checks.iter().filter(|check| check.what == what).count();

        assert_eq!(
            (
                checks.len(),
                count("syntax"),
                count("ansi"),
                count("terminal text")
            ),
            (30, 8, 14, 1)
        );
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
        assert_eq!(theme.set_named("background", "#102030"), Ok(()));
        assert_eq!(theme.color(Token::Background), Rgb::from_hex(0x0010_2030));
        assert_eq!(
            theme.color(Token::Foreground),
            darcula(Token::Foreground),
            "others stay"
        );
        assert_eq!(
            theme.set_named("backgroud", "#102030"),
            Err(ThemeError::UnknownToken("backgroud".to_owned()))
        );
        for bad in ["", "#12345", "#1234567", "#12345g", "red"] {
            assert_eq!(
                theme.set_named("border", bad),
                Err(ThemeError::BadColor(bad.to_owned()))
            );
        }
        assert_eq!(
            theme.color(Token::Border),
            darcula(Token::Border),
            "a refused entry changes nothing"
        );
        assert_eq!(Rgb::parse("FFAA00"), Ok(Rgb::from_hex(0x00ff_aa00)));
    }
}
