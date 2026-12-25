use serde::Deserialize;

use crate::pr_receipts::manifest::Better;

const GOAL: usize = 200;
const ARCHITECTURE: usize = 600;
const PATTERN: usize = 300;
const STEP: usize = 160;
const MAX_STEPS: usize = 8;
const MIN_RUNS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Surface {
    Ui,
    Api,
    Db,
    Perf,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Decision {
    pub question: String,
    pub choice: String,
    #[serde(default)]
    pub rejected: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Design {
    pub title: String,
    pub url: Option<String>,
    pub image: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum ContractKind {
    Api,
    Db,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Contract {
    pub kind: ContractKind,
    pub title: String,
    pub request: Option<String>,
    pub response: Option<String>,
    pub schema: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Metric {
    pub name: String,
    pub unit: String,
    pub better: Better,
    pub setup: String,
    pub baseline: Vec<f64>,
    pub target: f64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Plan {
    pub title: String,
    pub goal: String,
    pub architecture: String,
    pub pattern: String,
    pub diagram: Option<String>,
    pub touches: Vec<Surface>,
    #[serde(default)]
    pub decisions: Vec<Decision>,
    #[serde(default)]
    pub designs: Vec<Design>,
    #[serde(default)]
    pub contracts: Vec<Contract>,
    #[serde(default)]
    pub metrics: Vec<Metric>,
    pub steps: Vec<String>,
    #[serde(default)]
    pub assumptions: Vec<String>,
    #[serde(default)]
    pub not_doing: Vec<String>,
    #[serde(default)]
    pub open_questions: Vec<String>,
}

fn filled(text: Option<&String>) -> bool {
    text.is_some_and(|text| !text.trim().is_empty())
}

fn sized(name: &str, text: &str, max: usize) -> Option<String> {
    if text.trim().is_empty() {
        return Some(format!("`{name}` is empty"));
    }
    let length = text.chars().count();

    (length > max).then(|| {
        format!("`{name}` is {length} characters, over {max}: keep the essence, move detail to the steps or the code")
    })
}

impl Design {
    fn shown(&self) -> bool {
        self.url.as_ref().map_or_else(
            || filled(self.image.as_ref()),
            |url| url.starts_with("https://"),
        )
    }
}

impl Contract {
    fn complete(&self) -> bool {
        match self.kind {
            ContractKind::Api => filled(self.request.as_ref()) && filled(self.response.as_ref()),
            ContractKind::Db => filled(self.schema.as_ref()),
        }
    }
}

impl Plan {
    fn has_contract(&self, kind: ContractKind) -> bool {
        self.contracts.iter().any(|contract| contract.kind == kind)
    }

    fn surface_gap(&self, surface: Surface) -> Option<&'static str> {
        match surface {
            Surface::Ui => self.designs.is_empty().then_some(
                "touches ui and has no design: link the one it follows, or make one with Claude Design",
            ),
            Surface::Api => (!self.has_contract(ContractKind::Api))
                .then_some("touches api and has no example request and response"),
            Surface::Db => (!self.has_contract(ContractKind::Db))
                .then_some("touches db and has no example schema"),
            Surface::Perf => self
                .metrics
                .is_empty()
                .then_some("touches perf and has no baseline metric"),
        }
    }

    fn step_gaps(&self) -> impl Iterator<Item = String> + '_ {
        let count = self.steps.len();
        let total = (count == 0 || count > MAX_STEPS)
            .then(|| format!("`steps` has {count} entries: give 1 to {MAX_STEPS}"));

        total.into_iter().chain(
            self.steps
                .iter()
                .filter_map(|step| sized("step", step, STEP)),
        )
    }

    fn evidence_gaps(&self) -> impl Iterator<Item = String> + '_ {
        let designs = self
            .designs
            .iter()
            .filter(|design| !design.shown())
            .map(|design| {
                format!(
                    "design '{}' needs an https `url` or an `image`, and any `url` must be https",
                    design.title
                )
            });
        let contracts = self
            .contracts
            .iter()
            .filter(|contract| !contract.complete())
            .map(|contract| {
                format!(
                    "contract '{}' needs `request` and `response` (api) or `schema` (db)",
                    contract.title
                )
            });
        let metrics = self
            .metrics
            .iter()
            .filter(|metric| metric.baseline.len() < MIN_RUNS || metric.setup.trim().is_empty())
            .map(|metric| {
                format!(
                    "metric '{}' needs a `setup` and at least {MIN_RUNS} `baseline` runs",
                    metric.name
                )
            });

        designs.chain(contracts).chain(metrics)
    }

    pub(super) fn gaps(&self) -> Vec<String> {
        let essence = [
            sized("goal", &self.goal, GOAL),
            sized("architecture", &self.architecture, ARCHITECTURE),
            sized("pattern", &self.pattern, PATTERN),
        ];
        let surfaces = self
            .touches
            .iter()
            .filter_map(|surface| self.surface_gap(*surface))
            .map(str::to_owned);
        let questions = (!self.open_questions.is_empty()).then(|| {
            format!(
                "{} open question(s): ask them, or record the answer you assume under `assumptions`",
                self.open_questions.len()
            )
        });

        essence
            .into_iter()
            .flatten()
            .chain(surfaces)
            .chain(self.evidence_gaps())
            .chain(self.step_gaps())
            .chain(questions)
            .collect()
    }
}
