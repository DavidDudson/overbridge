//! How the Armada screen's dependency diagram and item list share the space.

use serde::{Deserialize, Serialize};

/// The diagram's part of the height is kept inside these, so neither panel is dragged away.
const LEAST: f32 = 0.15;
const MOST: f32 = 0.85;
const HALF: f32 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArmadaPanel {
    Diagram,
    List,
}

/// What one panel draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelShown {
    /// The other panel is maximised.
    Hidden,
    /// Its title row only.
    Folded,
    Open,
}

/// An older file lacks keys, which take defaults.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct ArmadaPanels {
    share: f32,
    diagram_folded: bool,
    list_folded: bool,
    maximised: Option<ArmadaPanel>,
}

impl Default for ArmadaPanels {
    fn default() -> Self {
        Self {
            share: HALF,
            diagram_folded: false,
            list_folded: false,
            maximised: None,
        }
    }
}

impl ArmadaPanels {
    #[must_use]
    pub fn shown(self, panel: ArmadaPanel) -> PanelShown {
        match self.maximised {
            Some(maximised) if maximised == panel => PanelShown::Open,
            Some(_) => PanelShown::Hidden,
            None if self.folded(panel) => PanelShown::Folded,
            None => PanelShown::Open,
        }
    }

    #[must_use]
    pub fn maximised(self, panel: ArmadaPanel) -> bool {
        self.maximised == Some(panel)
    }

    /// The diagram's part of the height while both panels are open.
    #[must_use]
    pub fn share(self) -> Option<f32> {
        let both = [ArmadaPanel::Diagram, ArmadaPanel::List]
            .into_iter()
            .all(|panel| self.shown(panel) == PanelShown::Open);

        both.then(|| self.share.clamp(LEAST, MOST))
    }

    const fn folded(self, panel: ArmadaPanel) -> bool {
        match panel {
            ArmadaPanel::Diagram => self.diagram_folded,
            ArmadaPanel::List => self.list_folded,
        }
    }

    const fn with_folded(self, panel: ArmadaPanel, folded: bool) -> Self {
        match panel {
            ArmadaPanel::Diagram => Self {
                diagram_folded: folded,
                ..self
            },
            ArmadaPanel::List => Self {
                list_folded: folded,
                ..self
            },
        }
    }

    /// Folding a maximised panel also restores the other.
    #[must_use]
    pub fn toggled_fold(self, panel: ArmadaPanel) -> Self {
        let folded = self.shown(panel) != PanelShown::Folded;

        Self {
            maximised: None,
            ..self.with_folded(panel, folded)
        }
    }

    /// A folded panel unfolds when maximised.
    #[must_use]
    pub fn toggled_maximise(self, panel: ArmadaPanel) -> Self {
        if self.maximised(panel) {
            return Self {
                maximised: None,
                ..self
            };
        }

        Self {
            maximised: Some(panel),
            ..self.with_folded(panel, false)
        }
    }

    #[must_use]
    pub const fn resized(self, share: f32) -> Self {
        Self {
            share: share.clamp(LEAST, MOST),
            ..self
        }
    }

    #[must_use]
    pub const fn evened(self) -> Self {
        Self {
            share: HALF,
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::ArmadaPanel::{Diagram, List};
    use super::PanelShown::{Folded, Hidden, Open};
    use super::*;

    fn shown(panels: ArmadaPanels) -> (PanelShown, PanelShown, Option<f32>) {
        (panels.shown(Diagram), panels.shown(List), panels.share())
    }

    #[rstest]
    #[case::as_opened(ArmadaPanels::default(), (Open, Open, Some(0.5)))]
    #[case::folded(ArmadaPanels::default().toggled_fold(List), (Open, Folded, None))]
    #[case::unfolded(ArmadaPanels::default().toggled_fold(List).toggled_fold(List), (Open, Open, Some(0.5)))]
    #[case::maximised(ArmadaPanels::default().toggled_maximise(List), (Hidden, Open, None))]
    #[case::restored(ArmadaPanels::default().toggled_maximise(List).toggled_maximise(List), (Open, Open, Some(0.5)))]
    #[case::maximised_from_folded(ArmadaPanels::default().toggled_fold(Diagram).toggled_maximise(Diagram), (Open, Hidden, None))]
    #[case::folded_while_maximised(ArmadaPanels::default().toggled_maximise(List).toggled_fold(List), (Open, Folded, None))]
    #[case::dragged_past_the_end(ArmadaPanels::default().resized(2.0), (Open, Open, Some(0.85)))]
    #[case::evened(ArmadaPanels::default().resized(0.3).evened(), (Open, Open, Some(0.5)))]
    fn each_change_leaves_the_panels_shown(
        #[case] panels: ArmadaPanels,
        #[case] expected: (PanelShown, PanelShown, Option<f32>),
    ) {
        assert_eq!(shown(panels), expected);
    }
}
