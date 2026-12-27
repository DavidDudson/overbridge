use crate::Outcome;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterKind {
    All,
    Slow,
    Failed,
    Retried,
    Large,
    /// Check runs that ended one way; the threshold key steps which.
    Outcome,
}

pub const CALL_KINDS: &[FilterKind] = &[
    FilterKind::All,
    FilterKind::Slow,
    FilterKind::Failed,
    FilterKind::Retried,
    FilterKind::Large,
];

pub const CHECK_KINDS: &[FilterKind] = &[
    FilterKind::All,
    FilterKind::Slow,
    FilterKind::Failed,
    FilterKind::Retried,
    FilterKind::Outcome,
];

const SLOW_STEPS: [u64; 4] = [10_000, 30_000, 60_000, 300_000];
const LARGE_STEPS: [u64; 3] = [10_000, 50_000, 200_000];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallFilter {
    pub kind: FilterKind,
    pub slow_ms: u64,
    pub large_chars: u64,
    pub outcome: Outcome,
}

impl Default for CallFilter {
    fn default() -> Self {
        Self {
            kind: FilterKind::All,
            slow_ms: 60_000,
            large_chars: 50_000,
            outcome: Outcome::Passed,
        }
    }
}

fn step_after(steps: &[u64], value: u64) -> u64 {
    steps
        .iter()
        .copied()
        .find(|step| *step > value)
        .or_else(|| steps.first().copied())
        .unwrap_or(value)
}

#[must_use]
pub fn duration_text(ms: u64) -> String {
    let secs = ms.saturating_add(500) / 1000;
    let mins = secs / 60;

    if secs < 60 {
        format!("{secs}s")
    } else if mins < 60 {
        format!("{mins}m{:02}s", secs % 60)
    } else {
        format!("{}h{:02}m", mins / 60, mins % 60)
    }
}

impl CallFilter {
    #[must_use]
    pub fn next_kind(self, kinds: &[FilterKind]) -> Self {
        let next = kinds
            .iter()
            .position(|kind| *kind == self.kind)
            .map_or(0, |at| at.saturating_add(1));
        let kind = kinds
            .get(next)
            .or_else(|| kinds.first())
            .copied()
            .unwrap_or(FilterKind::All);

        Self { kind, ..self }
    }

    #[must_use]
    pub fn next_threshold(self) -> Option<Self> {
        match self.kind {
            FilterKind::Slow => Some(Self {
                slow_ms: step_after(&SLOW_STEPS, self.slow_ms),
                ..self
            }),
            FilterKind::Large => Some(Self {
                large_chars: step_after(&LARGE_STEPS, self.large_chars),
                ..self
            }),
            FilterKind::Outcome => Some(Self {
                outcome: self.outcome.next(),
                ..self
            }),
            FilterKind::All | FilterKind::Failed | FilterKind::Retried => None,
        }
    }

    #[must_use]
    pub fn note(self) -> String {
        match self.kind {
            FilterKind::All => String::new(),
            FilterKind::Slow => format!("slow > {}", duration_text(self.slow_ms)),
            FilterKind::Failed => "failed".to_owned(),
            FilterKind::Retried => "retried".to_owned(),
            FilterKind::Outcome => format!("outcome {}", self.outcome.name()),
            FilterKind::Large => format!(
                "output > {}k chars",
                self.large_chars.saturating_add(500) / 1000
            ),
        }
    }
}
