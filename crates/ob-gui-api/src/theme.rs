use std::collections::BTreeMap;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rgb(u32);

const CHANNEL_SHIFT_RED: u32 = 16;
const CHANNEL_SHIFT_GREEN: u32 = 8;
const MASK: u32 = 0x00ff_ffff;
const HEX_DIGITS: usize = 6;

impl Rgb {
    /// From `0xRRGGBB`; higher bits are dropped.
    #[must_use]
    pub const fn from_hex(hex: u32) -> Self {
        Self(hex & MASK)
    }

    /// As `0xRRGGBB`.
    #[must_use]
    pub const fn hex(self) -> u32 {
        self.0
    }

    /// Reads `#rrggbb`; `#` is optional, any letter case.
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

    /// WCAG, 0 (black) to 1 (white).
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

    /// WCAG, 1 (identical) to 21 (black on white).
    #[must_use]
    pub fn contrast(self, other: Self) -> f64 {
        let (first, second) = (self.luminance(), other.luminance());
        (first.max(second) + 0.05) / (first.min(second) + 0.05)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThemeError {
    BadColor(String),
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

/// Panes ask the theme for a token, never a literal colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Token {
    /// Every background: panes, sidebar, bars, popups.
    Deck,
    /// Only the ground under the pointer.
    Hull,
    /// Decorative lines between panes, rows and sections.
    Line,
    /// Outlines of buttons, fields and popups.
    Edge,
    Ink,
    /// Titles, values and labels on fills.
    InkBright,
    /// Ids, times, metadata and removed lines.
    InkMuted,
    /// Fill of the one default action.
    Primary,
    /// Label on the `Primary` fill.
    PrimaryInk,
    Selected,
    /// Focus ring, active edge and links.
    Focus,
    /// Where typing goes: prompt and caret.
    Signal,
    /// Needs a decision from you.
    StatusAttention,
    /// CI, conflict, stuck. Also removed lines.
    StatusFailed,
    /// A stage in progress.
    StatusRunning,
    /// A stage finished, and added lines.
    StatusDone,
    /// Ready to merge.
    StageMergeable,
    StageMerged,
    /// The item an armada finishes first: its number, title and graph node.
    FocusItem,
    /// The CPU icon.
    ResourceCpu,
    /// The GPU icon.
    ResourceGpu,
    /// The memory icon.
    ResourceMemory,
    /// Behind script lines that reach outside the worktree.
    AttentionGround,
    /// Behind an error message.
    FailedGround,
    /// Added line background.
    DiffAdded,
    /// Removed line background.
    DiffRemoved,
    /// Changed words of an added line.
    DiffChanged,
    /// Added text in the diff pane, green in every theme.
    DiffAddedInk,
    /// Removed text in the diff pane, red in every theme.
    DiffRemovedInk,
    SyntaxKeyword,
    SyntaxString,
    SyntaxNumber,
    SyntaxComment,
    SyntaxFunction,
    SyntaxType,
    SyntaxConstant,
    SyntaxAttribute,
    TerminalForeground,
    TerminalBackground,
    TerminalCursor,
    TerminalSelection,
    /// ANSI colour 0 to 15: 0 to 7 normal, 8 to 15 bright.
    Ansi(u8),
    /// The fill of one group in a stacked graph, 0 to 4, taken in order. Never a status.
    Series(u8),
}

const ANSI_COUNT: u8 = 16;
/// The groups a stacked graph colours.
pub const SERIES_COUNT: u8 = 5;
const TOKEN_COUNT: usize = 62;

const NAMED: [(Token, &str); 41] = [
    (Token::Deck, "deck"),
    (Token::Hull, "hull"),
    (Token::Line, "line"),
    (Token::Edge, "edge"),
    (Token::Ink, "ink"),
    (Token::InkBright, "ink_bright"),
    (Token::InkMuted, "ink_muted"),
    (Token::Primary, "primary"),
    (Token::PrimaryInk, "primary_ink"),
    (Token::Selected, "selected"),
    (Token::Focus, "focus"),
    (Token::Signal, "signal"),
    (Token::StatusAttention, "status_attention"),
    (Token::StatusFailed, "status_failed"),
    (Token::StatusRunning, "status_running"),
    (Token::StatusDone, "status_done"),
    (Token::StageMergeable, "stage_mergeable"),
    (Token::StageMerged, "stage_merged"),
    (Token::FocusItem, "focus_item"),
    (Token::ResourceCpu, "resource_cpu"),
    (Token::ResourceGpu, "resource_gpu"),
    (Token::ResourceMemory, "resource_memory"),
    (Token::AttentionGround, "attention_ground"),
    (Token::FailedGround, "failed_ground"),
    (Token::DiffAdded, "diff_added"),
    (Token::DiffRemoved, "diff_removed"),
    (Token::DiffChanged, "diff_changed"),
    (Token::DiffAddedInk, "diff_added_ink"),
    (Token::DiffRemovedInk, "diff_removed_ink"),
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
    /// The 16 ANSI colours, then the series, last.
    pub fn all() -> impl Iterator<Item = Self> {
        NAMED
            .iter()
            .map(|(token, _)| *token)
            .chain((0..ANSI_COUNT).map(Self::Ansi))
            .chain((0..SERIES_COUNT).map(Self::Series))
    }

    /// The `snake_case` name a theme file uses (`ansi_3` for `Ansi(3)`, `series_1` for `Series(1)`).
    #[must_use]
    pub fn name(self) -> String {
        if let Self::Ansi(index) = self {
            return format!("ansi_{index}");
        }
        if let Self::Series(index) = self {
            return format!("series_{index}");
        }
        NAMED
            .iter()
            .find(|(token, _)| *token == self)
            .map_or_else(String::new, |(_, name)| (*name).to_owned())
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::all().find(|token| token.name() == name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    colors: BTreeMap<Token, Rgb>,
    shadow: Shadow,
}

/// As the design states it in CSS; nothing that rests on a pane casts one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shadow {
    pub color: Rgb,
    pub alpha: u8,
    pub offset_y: u16,
    pub blur: u16,
    pub spread: u16,
}

const fn drop_shadow(color: u32, alpha: u8) -> Shadow {
    Shadow {
        color: Rgb::from_hex(color),
        alpha,
        offset_y: 8,
        blur: 24,
        spread: 0,
    }
}

/// High contrast draws a 1px white ring, not a drop.
const RING: Shadow = Shadow {
    color: Rgb::from_hex(0x00ff_ffff),
    alpha: 0xff,
    offset_y: 0,
    blur: 0,
    spread: 1,
};

/// In [`Token::all`] order: artboard greys, blues and statuses, but a bluer `hull` so hover shows; `JetBrains` syntax and ANSI. `status_running` is lighter than the artboard's `#3f7cbc`, which is under the contrast floor on `hull`.
const DARCULA: [u32; TOKEN_COUNT] = [
    0x002b_2b2b, // deck
    0x002e_4257, // hull
    0x0050_5050, // line
    0x0094_9799, // edge
    0x00bb_bbbb, // ink
    0x00df_e1e5, // ink_bright
    0x00aa_adb0, // ink_muted
    0x0036_5880, // primary
    0x00df_e1e5, // primary_ink
    0x0011_3a5c, // selected
    0x0058_9df6, // focus
    0x00cc_7832, // signal
    0x00ff_c66d, // status_attention
    0x00ff_9a96, // status_failed
    0x008a_b4d6, // status_running
    0x0098_bd80, // status_done
    0x0098_bd80, // stage_mergeable
    0x00c3_a6d8, // stage_merged
    0x00b6_e35c, // focus_item
    0x004e_c9c0, // resource_cpu
    0x00e8_8bc4, // resource_gpu
    0x00a9_a1ff, // resource_memory
    0x0052_503a, // attention_ground
    0x0045_302b, // failed_ground
    0x0029_4436, // diff_added
    0x004a_2e30, // diff_removed
    0x0038_5570, // diff_changed
    0x0098_bd80, // diff_added_ink
    0x00ff_9a96, // diff_removed_ink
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
    0x0033_8ced, // series_0
    0x00e7_6624, // series_1
    0x0000_a888, // series_2
    0x00d2_8e05, // series_3
    0x00e2_4d8b, // series_4
];

/// In [`Token::all`] order; syntax, terminal, ANSI and changed-word colours are not from the artboard and clear the contrast floors.
const DAYLIGHT: [u32; TOKEN_COUNT] = [
    0x00f5_f2e9, // deck
    0x00ca_dcf0, // hull
    0x00cb_c4b1, // line
    0x006b_6f6e, // edge
    0x0012_171c, // ink
    0x0012_171c, // ink_bright
    0x0047_525c, // ink_muted
    0x0000_5e6c, // primary
    0x00ff_fdf6, // primary_ink
    0x00cf_e2e2, // selected
    0x0000_5e6c, // focus
    0x007a_4300, // signal
    0x007a_4300, // status_attention
    0x00a3_241a, // status_failed
    0x001f_4f8a, // status_running
    0x001d_6b3c, // status_done
    0x001d_6b3c, // stage_mergeable
    0x005a_3a9e, // stage_merged
    0x003f_6212, // focus_item
    0x0000_6a66, // resource_cpu
    0x0093_296b, // resource_gpu
    0x004a_3bb0, // resource_memory
    0x00f0_e2c4, // attention_ground
    0x00f6_ded7, // failed_ground
    0x00d8_e8d2, // diff_added
    0x00f6_dada, // diff_removed
    0x00b9_d4ea, // diff_changed
    0x001d_6b3c, // diff_added_ink
    0x00a3_241a, // diff_removed_ink
    0x0000_33b3, // syntax_keyword
    0x0006_7d17, // syntax_string
    0x0017_50eb, // syntax_number
    0x006b_6f6e, // syntax_comment
    0x0000_627a, // syntax_function
    0x002b_4a5e, // syntax_type
    0x0087_1094, // syntax_constant
    0x007d_6300, // syntax_attribute
    0x0012_171c, // terminal_foreground
    0x00f5_f2e9, // terminal_background
    0x0012_171c, // terminal_cursor
    0x00b5_d5d8, // terminal_selection
    0x00e6_e0cf, // ansi_0 black
    0x00a3_241a, // ansi_1 red
    0x001d_6b3c, // ansi_2 green
    0x008a_5a00, // ansi_3 yellow
    0x001f_4f8a, // ansi_4 blue
    0x007d_2e8c, // ansi_5 magenta
    0x0000_5e6c, // ansi_6 cyan
    0x0047_525c, // ansi_7 white
    0x006b_6f6e, // ansi_8 bright black
    0x00c2_372b, // ansi_9 bright red
    0x002e_7d4a, // ansi_10 bright green
    0x0094_6200, // ansi_11 bright yellow
    0x002a_66b0, // ansi_12 bright blue
    0x0094_40a5, // ansi_13 bright magenta
    0x000a_7686, // ansi_14 bright cyan
    0x0012_171c, // ansi_15 bright white
    0x0025_7de0, // series_0
    0x00d4_571a, // series_1
    0x0000_8a6e, // series_2
    0x009c_6b00, // series_3
    0x00c9_3d79, // series_4
];

/// In [`Token::all`] order; values the artboard lacks are chosen as for [`DAYLIGHT`].
const CONTRAST: [u32; TOKEN_COUNT] = [
    0x0000_0000, // deck
    0x003d_3d3d, // hull
    0x008a_8a8a, // line
    0x00ff_ffff, // edge
    0x00ff_ffff, // ink
    0x00ff_ffff, // ink_bright
    0x00e6_e6e6, // ink_muted
    0x00ff_d400, // primary
    0x0000_0000, // primary_ink
    0x0033_3333, // selected
    0x00ff_d400, // focus
    0x00ff_d400, // signal
    0x00ff_d400, // status_attention
    0x00ff_d400, // status_failed
    0x00ff_ffff, // status_running
    0x00ff_ffff, // status_done
    0x00ff_ffff, // stage_mergeable
    0x00ff_ffff, // stage_merged
    0x00b6_ff5c, // focus_item
    0x004f_f0e0, // resource_cpu
    0x00ff_8ad8, // resource_gpu
    0x00b9_b0ff, // resource_memory
    0x0026_2626, // attention_ground
    0x0026_2626, // failed_ground
    0x0026_2626, // diff_added
    0x0026_2626, // diff_removed
    0x0059_5959, // diff_changed
    0x005f_ff5f, // diff_added_ink
    0x00ff_9a96, // diff_removed_ink
    0x006c_b8ff, // syntax_keyword
    0x007d_ff8a, // syntax_string
    0x005c_e1ff, // syntax_number
    0x00b0_b0b0, // syntax_comment
    0x00ff_d400, // syntax_function
    0x00ff_ffff, // syntax_type
    0x00e0_a0ff, // syntax_constant
    0x00ff_b000, // syntax_attribute
    0x00ff_ffff, // terminal_foreground
    0x0000_0000, // terminal_background
    0x00ff_ffff, // terminal_cursor
    0x0040_4040, // terminal_selection
    0x0026_2626, // ansi_0 black
    0x00ff_6b6b, // ansi_1 red
    0x005f_e35f, // ansi_2 green
    0x00ff_d400, // ansi_3 yellow
    0x006c_b8ff, // ansi_4 blue
    0x00e0_8cff, // ansi_5 magenta
    0x004d_e1e1, // ansi_6 cyan
    0x00e6_e6e6, // ansi_7 white
    0x008a_8a8a, // ansi_8 bright black
    0x00ff_9a9a, // ansi_9 bright red
    0x009c_ff9c, // ansi_10 bright green
    0x00ff_e866, // ansi_11 bright yellow
    0x00a3_d2ff, // ansi_12 bright blue
    0x00f0_b8ff, // ansi_13 bright magenta
    0x0099_f5f5, // ansi_14 bright cyan
    0x00ff_ffff, // ansi_15 bright white
    0x0033_8ced, // series_0
    0x00e7_6624, // series_1
    0x0000_a888, // series_2
    0x00d2_8e05, // series_3
    0x00e2_4d8b, // series_4
];

struct Builtin {
    name: &'static str,
    title: &'static str,
    colors: &'static [u32; TOKEN_COUNT],
    shadow: Shadow,
}

/// The default first.
const BUILTINS: [Builtin; 3] = [
    Builtin {
        name: "darcula",
        title: "Darcula",
        colors: &DARCULA,
        shadow: drop_shadow(0, 0x80),
    },
    Builtin {
        name: "daylight",
        title: "Daylight",
        colors: &DAYLIGHT,
        shadow: drop_shadow(0x0012_171c, 0x40),
    },
    Builtin {
        name: "contrast",
        title: "High contrast",
        colors: &CONTRAST,
        shadow: RING,
    },
];

impl Builtin {
    fn theme(&self) -> Theme {
        Theme {
            colors: Token::all()
                .zip(self.colors)
                .map(|(token, hex)| (token, Rgb::from_hex(*hex)))
                .collect(),
            shadow: self.shadow,
        }
    }
}

impl Theme {
    #[must_use]
    pub fn darcula() -> Self {
        BUILTINS[0].theme()
    }

    #[must_use]
    pub fn builtin(name: &str) -> Option<Self> {
        BUILTINS
            .iter()
            .find(|builtin| builtin.name == name)
            .map(Builtin::theme)
    }

    /// Name and title, the default first.
    pub fn builtins() -> impl Iterator<Item = (&'static str, &'static str)> {
        BUILTINS.iter().map(|builtin| (builtin.name, builtin.title))
    }

    /// Dark text on a light ground.
    #[must_use]
    pub fn is_light(&self) -> bool {
        self.color(Token::Deck).luminance() > self.color(Token::Ink).luminance()
    }

    #[must_use]
    pub fn color(&self, token: Token) -> Rgb {
        self.colors.get(&token).copied().unwrap_or(Rgb::from_hex(0))
    }

    /// Veil behind a dialog, with opacity: near black in every theme.
    #[must_use]
    pub const fn scrim(&self) -> (Rgb, u8) {
        (Rgb::from_hex(0x001e_1f20), 0xc0)
    }

    /// Of a menu, dialog, tooltip or notice.
    #[must_use]
    pub const fn shadow(&self) -> Shadow {
        self.shadow
    }

    /// By its theme-file name.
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

    fn resource_checks() -> impl Iterator<Item = ContrastCheck> {
        [Token::Deck, Token::Hull, Token::Selected]
            .into_iter()
            .flat_map(|surface| {
                [
                    Token::ResourceCpu,
                    Token::ResourceGpu,
                    Token::ResourceMemory,
                ]
                .map(|icon| ContrastCheck {
                    what: "resource icon",
                    text: icon,
                    surface,
                    floor: 3.0,
                })
            })
    }

    fn diff_text_checks() -> impl Iterator<Item = ContrastCheck> {
        [Token::Deck, Token::Hull, Token::Selected]
            .into_iter()
            .flat_map(|surface| {
                [Token::DiffAddedInk, Token::DiffRemovedInk].map(|text| ContrastCheck {
                    what: "diff text",
                    text,
                    surface,
                    floor: 4.5,
                })
            })
    }

    /// ANSI black (0) and bright black (8) are meant to be dark and are left out.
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
            check(
                "terminal copied hint",
                Token::TerminalForeground,
                Token::TerminalSelection,
                4.5,
            ),
        ];
        for surface in [Token::Deck, Token::Hull, Token::Selected] {
            checks.push(check("focus ring", Token::Focus, surface, 3.0));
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
                Token::FocusItem,
            ] {
                checks.push(check("status", text, surface, 4.5));
            }
        }
        checks.push(check(
            "label on a fill",
            Token::PrimaryInk,
            Token::Primary,
            4.5,
        ));
        checks.push(check("badge", Token::Deck, Token::StatusAttention, 4.5));
        checks.extend(Self::resource_checks());
        checks.extend(Self::diff_text_checks());
        for surface in [
            Token::AttentionGround,
            Token::FailedGround,
            Token::DiffAdded,
            Token::DiffRemoved,
            Token::DiffChanged,
        ] {
            checks.push(check("label on a fill", Token::InkBright, surface, 4.5));
        }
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
        for index in 0..SERIES_COUNT {
            checks.push(check("series", Token::Series(index), Token::Deck, 3.0));
        }

        checks
    }

    #[must_use]
    pub fn ratio(&self, check: &ContrastCheck) -> f64 {
        self.color(check.text).contrast(self.color(check.surface))
    }
}

/// Floors: 4.5:1 for text, statuses, diffs and terminal text; 3:1 for outlines, the prompt mark, syntax and ANSI colours.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContrastCheck {
    pub what: &'static str,
    pub text: Token,
    pub surface: Token,
    pub floor: f64,
}

#[cfg(test)]
mod tests {
    #[test]
    fn each_built_in_theme_keeps_the_designs_shadow() {
        let cases = [
            ("darcula", (0x0000_0000, 0x80, 8, 24, 0)),
            ("daylight", (0x0012_171c, 0x40, 8, 24, 0)),
            ("contrast", (0x00ff_ffff, 0xff, 0, 0, 1)),
        ];

        for (name, expected) in cases {
            let shadow = Theme::builtin(name).expect("a built-in").shadow();
            let drawn = (
                shadow.color.hex(),
                shadow.alpha,
                shadow.offset_y,
                shadow.blur,
                shadow.spread,
            );
            assert_eq!(drawn, expected, "{name}");
        }
    }

    use super::*;

    fn darcula(token: Token) -> Rgb {
        Theme::darcula().color(token)
    }

    #[test]
    fn every_token_has_one_unique_name_that_reads_back() {
        let tokens: Vec<Token> = Token::all().collect();
        let mut names: Vec<String> = tokens.iter().map(|token| token.name()).collect();
        assert_eq!(tokens.len(), TOKEN_COUNT);
        for token in &tokens {
            assert_eq!(Token::from_name(&token.name()), Some(*token));
        }
        names.sort();
        names.dedup();
        assert_eq!(names.len(), tokens.len(), "two tokens share a name");
    }

    #[test]
    fn the_sixteen_ansi_colours_are_distinct() {
        for (name, _) in Theme::builtins() {
            let theme = Theme::builtin(name).expect("a built-in");
            let mut seen: Vec<Rgb> = (0..ANSI_COUNT)
                .map(|index| theme.color(Token::Ansi(index)))
                .collect();
            seen.sort();
            seen.dedup();
            assert_eq!(seen.len(), usize::from(ANSI_COUNT), "{name}");
        }
    }

    #[test]
    fn text_stays_readable_on_the_surface_it_is_drawn_on() {
        for (name, _) in Theme::builtins() {
            let theme = Theme::builtin(name).expect("a built-in");
            for check in Theme::contrast_checks() {
                let ratio = theme.ratio(&check);
                assert!(
                    ratio >= check.floor,
                    "{name}: {} ({:?} on {:?}) is {ratio:.2}:1, below {}:1",
                    check.what,
                    check.text,
                    check.surface,
                    check.floor
                );
            }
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
                count("ansi"),
                count("diff text")
            ),
            (91, 9, 21, 6, 4, 8, 14, 6)
        );
    }

    #[test]
    fn darcula_takes_the_artboard_values() {
        let cases = [
            (Token::Deck, 0x002b_2b2b),
            (Token::Hull, 0x002e_4257),
            (Token::Line, 0x0050_5050),
            (Token::Edge, 0x0094_9799),
            (Token::Ink, 0x00bb_bbbb),
            (Token::InkBright, 0x00df_e1e5),
            (Token::InkMuted, 0x00aa_adb0),
            (Token::Primary, 0x0036_5880),
            (Token::PrimaryInk, 0x00df_e1e5),
            (Token::Selected, 0x0011_3a5c),
            (Token::Focus, 0x0058_9df6),
            (Token::Signal, 0x00cc_7832),
            (Token::StatusAttention, 0x00ff_c66d),
            (Token::StatusFailed, 0x00ff_9a96),
            (Token::StatusRunning, 0x008a_b4d6),
            (Token::StatusDone, 0x0098_bd80),
            (Token::StageMergeable, 0x0098_bd80),
            (Token::StageMerged, 0x00c3_a6d8),
            (Token::ResourceCpu, 0x004e_c9c0),
            (Token::ResourceGpu, 0x00e8_8bc4),
            (Token::ResourceMemory, 0x00a9_a1ff),
            (Token::AttentionGround, 0x0052_503a),
            (Token::FailedGround, 0x0045_302b),
            (Token::DiffAdded, 0x0029_4436),
            (Token::DiffRemoved, 0x004a_2e30),
            (Token::DiffChanged, 0x0038_5570),
        ];
        for (token, hex) in cases {
            assert_eq!(darcula(token), Rgb::from_hex(hex), "{token:?}");
        }
    }

    #[test]
    fn the_light_and_high_contrast_themes_take_the_artboard_values() {
        let cases = [
            (Token::Deck, 0x00f5_f2e9, 0x0000_0000),
            (Token::Hull, 0x00ca_dcf0, 0x003d_3d3d),
            (Token::Line, 0x00cb_c4b1, 0x008a_8a8a),
            (Token::Edge, 0x006b_6f6e, 0x00ff_ffff),
            (Token::Ink, 0x0012_171c, 0x00ff_ffff),
            (Token::InkBright, 0x0012_171c, 0x00ff_ffff),
            (Token::InkMuted, 0x0047_525c, 0x00e6_e6e6),
            (Token::Primary, 0x0000_5e6c, 0x00ff_d400),
            (Token::PrimaryInk, 0x00ff_fdf6, 0x0000_0000),
            (Token::Selected, 0x00cf_e2e2, 0x0033_3333),
            (Token::Focus, 0x0000_5e6c, 0x00ff_d400),
            (Token::Signal, 0x007a_4300, 0x00ff_d400),
            (Token::StatusAttention, 0x007a_4300, 0x00ff_d400),
            (Token::StatusFailed, 0x00a3_241a, 0x00ff_d400),
            (Token::StatusRunning, 0x001f_4f8a, 0x00ff_ffff),
            (Token::StatusDone, 0x001d_6b3c, 0x00ff_ffff),
            (Token::StageMergeable, 0x001d_6b3c, 0x00ff_ffff),
            (Token::StageMerged, 0x005a_3a9e, 0x00ff_ffff),
            (Token::ResourceCpu, 0x0000_6a66, 0x004f_f0e0),
            (Token::ResourceGpu, 0x0093_296b, 0x00ff_8ad8),
            (Token::ResourceMemory, 0x004a_3bb0, 0x00b9_b0ff),
            (Token::AttentionGround, 0x00f0_e2c4, 0x0026_2626),
            (Token::FailedGround, 0x00f6_ded7, 0x0026_2626),
            (Token::DiffAdded, 0x00d8_e8d2, 0x0026_2626),
        ];
        let [daylight, contrast] =
            ["daylight", "contrast"].map(|name| Theme::builtin(name).expect("a built-in"));
        for (token, light, high) in cases {
            assert_eq!(daylight.color(token), Rgb::from_hex(light), "{token:?}");
            assert_eq!(contrast.color(token), Rgb::from_hex(high), "{token:?}");
        }
        assert_eq!(
            (
                daylight.is_light(),
                contrast.is_light(),
                Theme::darcula().is_light()
            ),
            (true, false, false)
        );
        assert_eq!(Theme::builtin("solarized"), None);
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
