//! What sets one race apart from another: its tones, its two hulls and its face.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::palette::{self, Colour};

/// One alien race; each repo flies one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Race {
    Tallybacks,
    Wardclaws,
    Weavers,
    Haulwhales,
    Drifters,
    Quillwings,
    Stonekin,
}

impl Race {
    pub const ALL: [Self; 7] = [
        Self::Tallybacks,
        Self::Wardclaws,
        Self::Weavers,
        Self::Haulwhales,
        Self::Drifters,
        Self::Quillwings,
        Self::Stonekin,
    ];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Tallybacks => "Tallybacks",
            Self::Wardclaws => "Wardclaws",
            Self::Weavers => "Weavers",
            Self::Haulwhales => "Haulwhales",
            Self::Drifters => "Drifters",
            Self::Quillwings => "Quillwings",
            Self::Stonekin => "Stonekin",
        }
    }

    pub(super) const fn tones(self) -> [Colour; 6] {
        match self {
            Self::Tallybacks => palette::TALLYBACKS,
            Self::Wardclaws => palette::WARDCLAWS,
            Self::Weavers => palette::WEAVERS,
            Self::Haulwhales => palette::HAULWHALES,
            Self::Drifters => palette::DRIFTERS,
            Self::Quillwings => palette::QUILLWINGS,
            Self::Stonekin => palette::STONEKIN,
        }
    }

    /// The top half of the scout, nose right.
    pub(super) const fn scout(self) -> [&'static str; 6] {
        match self {
            Self::Tallybacks => [
                ".....hh........",
                "..h.dggd.h.....",
                "...dgwwgdh..hh.",
                ".hdgwaawgd.hd..",
                "..dgwwwwgdgggd.",
                ".ddddddddhgccg.",
            ],
            Self::Wardclaws => [
                "......gggwww...",
                "....dgggd..gww.",
                "..ddgd.......w.",
                ".dggwwwg.......",
                "ddgwaawwwg.....",
                "dggwaawwccwg...",
            ],
            Self::Weavers => [
                "...h......h....",
                "..h.h...hh.hh..",
                "..h..hhh.....h.",
                "...dggd.hgg.hh.",
                ".dgwaawgdgwwh..",
                ".dgaaaawdgwcc..",
            ],
            Self::Haulwhales => [
                "gd.............",
                ".gd..ddddd.....",
                "..gdgggggggdd..",
                "...gggwwwwwwgg.",
                "..dgwwaawaawwgg",
                ".dgwwwaawaawwcg",
            ],
            Self::Drifters => [
                "........dggd...",
                "..h.h.hdgwwgd..",
                ".h.h.h.gwwwwgd.",
                "......dgwaawwg.",
                "h.h.hhdgwaawcwg",
                "......dgwwwwccg",
            ],
            Self::Quillwings => [
                ".ddgg..........",
                ".dgwwwg........",
                "..dgwawwgg.....",
                "...dgwaawwwg...",
                "....ddggwwwg.g.",
                "..dggggggwwccg.",
            ],
            Self::Stonekin => [
                "....dddd.......",
                "..ddggggdd.....",
                ".ddgwggwggdd...",
                "hhdggaagggwgd..",
                ".hdgwaagwgggwd.",
                "hhdggggggwgccd.",
            ],
        }
    }

    /// The left half of the face.
    pub(super) const fn face(self) -> &'static [&'static str] {
        match self {
            Self::Tallybacks => &[
                "..h....", "...h...", "..dgggg", ".dgwwww", ".gwwwww", "dgwccww", "dgwccww",
                ".gwwwww", ".dgwwhh", "..dgggg", ".hdgdgd", "h.d.d..",
            ],
            Self::Wardclaws => &[
                "gw.g...", "g.wg.c.", "gww..d.", ".g.dggg", ".ddgwww", "..gwwww", ".dgwwww",
                "hdggwhh", ".hdgggg", "h.hdddd", "..h.h..",
            ],
            Self::Weavers => &[
                "h......", ".h..ddg", "..hdgww", "h.dgwww", ".hgwcwc", "..gwwww", ".hgcwwc",
                "h.dgwww", ".hhdghh", "h..hddg", "..h.h..",
            ],
            Self::Haulwhales => &[
                "......h", ".....hg", "..dgggg", ".dgwwww", "dgwwwww", "dgcwwww", "dgwwwww",
                ".ggwwww", ".dhhhhh", "..dgggg", "gd.dddd",
            ],
            Self::Drifters => &[
                "...dggg", "..dgwww", ".dgwwww", ".gwwwww", ".gwccww", ".gwccww", "dgwwwhh",
                "dggwwww", ".d.d.d.", ".h.h.h.", "h..h..h",
            ],
            Self::Quillwings => &[
                "h..h...", ".h..h..", "..hdggg", "..dgwww", ".gwwwww", "gwccwww", "gwccwwd",
                ".gwwwdd", "..gwwwd", ".dggwww", "dgdgggg",
            ],
            Self::Stonekin => &[
                "..dggg.", ".dgggwg", "dggwggg", "dgwgggw", "dghhggg", "dghcggg", "dgggggw",
                "ggwgghh", "dgghhhh", ".dggggg", "..dd.dd",
            ],
        }
    }

    /// The mother ship's length, and its width out from the keel.
    pub(super) const fn size(self) -> (u8, u8) {
        match self {
            Self::Tallybacks => (55, 18),
            Self::Wardclaws => (57, 20),
            Self::Weavers => (57, 21),
            Self::Haulwhales => (59, 19),
            Self::Drifters | Self::Stonekin => (57, 19),
            Self::Quillwings => (57, 23),
        }
    }

    /// Where a scout's flames start, along and out from its middle.
    pub(super) const fn engines(self) -> &'static [(i8, i8)] {
        match self {
            Self::Tallybacks | Self::Wardclaws | Self::Weavers => &[(-7, 0)],
            Self::Haulwhales => &[(-6, -2), (-6, 2)],
            Self::Drifters => &[(-1, 0)],
            Self::Quillwings => &[(-6, 0)],
            Self::Stonekin => &[(-7, -3), (-7, 3)],
        }
    }

    pub(super) const fn mother_engines(self) -> &'static [(i8, i8)] {
        match self {
            Self::Tallybacks => &[(-26, -5), (-26, 5)],
            Self::Wardclaws => &[(-27, -4), (-27, 4)],
            Self::Weavers => &[(-27, -3), (-27, 3)],
            Self::Haulwhales => &[(-24, -5), (-24, 0), (-24, 5)],
            Self::Drifters => &[(-5, -8), (-5, 0), (-5, 8)],
            Self::Quillwings => &[(-27, 0)],
            Self::Stonekin => &[(-27, -6), (-27, 6)],
        }
    }

    /// The mother ship's running lights on one side; the other mirrors them.
    pub(super) const fn lights(self) -> [(i8, i8); 3] {
        match self {
            Self::Tallybacks => [(-22, 9), (-4, 13), (21, 6)],
            Self::Wardclaws => [(-11, 12), (16, 16), (26, 11)],
            Self::Weavers => [(-15, 12), (5, 5), (22, 3)],
            Self::Haulwhales => [(-9, 15), (12, 11), (26, 3)],
            Self::Drifters => [(3, 14), (16, 11), (24, 4)],
            Self::Quillwings => [(-7, 21), (-16, 12), (24, 3)],
            Self::Stonekin => [(-13, 13), (3, 14), (13, 4)],
        }
    }
}
