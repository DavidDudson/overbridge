//! The recently-finished list under the cards (`finishedRows` of `src/sidebar.ts`, `finishedAs` of `src/cleanup-log.ts`).

use ob_state::{Stage, StageGroup};
use ob_termtext::{dim, fit, strip_control, text_width};
use serde::Deserialize;
use serde_json::Value;

use crate::card::group_header;
use crate::look::Tone;
use crate::text::duration_text;

const FINISHED_TITLE: &str = "recently finished";
const FINISHED_GLYPH: &str = "✓";
/// Narrowest cut of a name before the verdict claims the row.
const FINISHED_LABEL_MIN: usize = 10;
/// Rows a header and one entry need.
const MIN_SPARE_ROWS: usize = 2;

/// One finished removal, as the state file keeps it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Finished {
    pub ws: String,
    pub label: String,
    pub at_ms: f64,
    /// `removed` or `failed`; only a removal is listed.
    #[serde(default)]
    pub outcome: Option<String>,
    pub cause: String,
    #[serde(default)]
    pub stage: Option<String>,
    #[serde(default)]
    pub pr: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FinishedAs {
    Merged,
    PrOpen,
    Abandoned,
    Unknown,
}

impl FinishedAs {
    const fn word(self) -> &'static str {
        match self {
            Self::Merged => "merged",
            Self::PrOpen => "PR open",
            Self::Abandoned => "abandoned",
            Self::Unknown => "unknown",
        }
    }
}

impl Finished {
    /// The last stage the workspace reached, when it names a known one (`lastStage`).
    fn last_stage(&self) -> Option<Stage> {
        self.stage
            .as_ref()
            .and_then(|name| serde_json::from_value(Value::String(name.clone())).ok())
    }

    fn finished_as(&self) -> FinishedAs {
        let stage = self.last_stage();

        if self.cause == "merged"
            || self.pr.as_deref() == Some("merged")
            || stage == Some(Stage::Merged)
        {
            return FinishedAs::Merged;
        }

        if self.pr.as_deref() == Some("open") {
            return FinishedAs::PrOpen;
        }

        match stage.map(Stage::group) {
            None => FinishedAs::Unknown,
            Some(StageGroup::Local) => FinishedAs::Abandoned,
            Some(StageGroup::Remote | StageGroup::People | StageGroup::Land) => FinishedAs::PrOpen,
        }
    }

    fn text(&self) -> String {
        let verdict = self.finished_as();

        match (verdict, self.last_stage()) {
            (FinishedAs::Unknown, _) => format!("removed · {}", self.cause),
            (FinishedAs::Merged, _) | (_, None) => verdict.word().to_owned(),
            (_, Some(stage)) => format!("{} · {}", verdict.word(), stage.label()),
        }
    }

    fn row(&self, inner: usize, now: f64) -> String {
        let shown = if self.label.is_empty() {
            &self.ws
        } else {
            &self.label
        };
        let name = strip_control(shown);
        let tail = format!(
            " {} · {}",
            self.text(),
            duration_text((now - self.at_ms).max(0.0), false)
        );
        let room = FINISHED_LABEL_MIN
            .min(text_width(&name))
            .max(inner.saturating_sub(text_width(&tail)));

        dim(&fit(&format!("{}{tail}", fit(&name, room)), inner))
    }
}

/// The list under the cards: a header and one row per finished removal, cut to `spare` rows; none when fewer than two rows are spare.
#[must_use]
pub fn finished_rows(finished: &[Finished], inner: usize, now: f64, spare: usize) -> Vec<String> {
    if finished.is_empty() || spare < MIN_SPARE_ROWS {
        return Vec::new();
    }

    std::iter::once(group_header(FINISHED_GLYPH, FINISHED_TITLE, Tone::Dim, inner))
        .chain(finished.iter().map(|record| record.row(inner, now)))
        .take(spare)
        .collect()
}
