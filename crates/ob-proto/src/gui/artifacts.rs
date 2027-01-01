//! What a workspace wrote for the user: the `artifacts` views.

use serde::{Deserialize, Serialize};

use super::Figure;

wire_enum! {
    ArtifactKind {
        Plan => "plan",
        TestPlan => "test-plan",
        Handoff => "handoff",
        Review => "review",
        PrBody => "pr-body",
        Check => "check",
        Scratch => "scratch",
        Evidence => "evidence",
        Design => "design",
        Link => "link",
    }
}

/// The group an artifact is listed under, in listing order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ArtifactCategory {
    Evidence,
    Plans,
    Designs,
    Links,
    Reviews,
    Checks,
    Handoffs,
    Notes,
}

impl ArtifactCategory {
    pub const ALL: [Self; 8] = [
        Self::Evidence,
        Self::Plans,
        Self::Designs,
        Self::Links,
        Self::Reviews,
        Self::Checks,
        Self::Handoffs,
        Self::Notes,
    ];

    #[must_use]
    pub const fn of(kind: &ArtifactKind) -> Self {
        match kind {
            ArtifactKind::Evidence => Self::Evidence,
            ArtifactKind::Plan | ArtifactKind::TestPlan => Self::Plans,
            ArtifactKind::Design => Self::Designs,
            ArtifactKind::Link => Self::Links,
            ArtifactKind::Review => Self::Reviews,
            ArtifactKind::Check => Self::Checks,
            ArtifactKind::Handoff => Self::Handoffs,
            ArtifactKind::PrBody | ArtifactKind::Scratch | ArtifactKind::Unknown => Self::Notes,
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Evidence => "Evidence",
            Self::Plans => "Plans",
            Self::Designs => "Designs",
            Self::Links => "Claude artifacts",
            Self::Reviews => "Reviews",
            Self::Checks => "Checks",
            Self::Handoffs => "Handoffs",
            Self::Notes => "Notes",
        }
    }

    /// What the user comes for is open until folded; the rest is folded until opened.
    #[must_use]
    pub const fn open_at_first(self) -> bool {
        matches!(
            self,
            Self::Evidence | Self::Plans | Self::Designs | Self::Links
        )
    }
}

/// One line of a grouped list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactLine {
    Head {
        category: ArtifactCategory,
        count: usize,
        open: bool,
    },
    /// The index into the list that was grouped.
    Row(usize),
}

/// A head for each category that holds any of `kinds`, followed by its rows while it is open.
/// `flipped` are the categories the user turned from how they start.
#[must_use]
pub fn artifact_lines(
    kinds: &[&ArtifactKind],
    flipped: &std::collections::BTreeSet<ArtifactCategory>,
) -> Vec<ArtifactLine> {
    ArtifactCategory::ALL
        .into_iter()
        .flat_map(|category| {
            let rows: Vec<usize> = (0..)
                .zip(kinds)
                .filter(|(_, kind)| ArtifactCategory::of(kind) == category)
                .map(|(index, _)| index)
                .collect();
            let open = category.open_at_first() != flipped.contains(&category);
            let head = (!rows.is_empty()).then_some(ArtifactLine::Head {
                category,
                count: rows.len(),
                open,
            });

            head.into_iter().chain(
                rows.into_iter()
                    .filter(move |_| open)
                    .map(ArtifactLine::Row),
            )
        })
        .collect()
}

/// One artifact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ArtifactRow {
    /// Unique within its workspace.
    pub id: String,
    pub ws: String,
    pub kind: ArtifactKind,
    pub title: String,
    /// Where it was found: plan mode, handoff, registered, tmp, mob-review, check,
    /// receipts or plan page.
    pub source: String,
    /// Absent for a check result, which has no file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Epoch ms of the last write.
    pub at: Figure,
    /// Markdown; only the view of one artifact carries it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The claude.ai page of a `link` artifact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The places a failed check named; only the view of one artifact carries them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<ArtifactProblem>,
}

/// A file and line of a repo of the workspace, and what a check said there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ArtifactProblem {
    /// The repo folder.
    pub repo: String,
    pub path: String,
    pub line: u32,
    pub message: String,
}

/// `artifacts[/<ws>[/<id>]]`: newest first.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Artifacts {
    pub artifacts: Vec<ArtifactRow>,
}
