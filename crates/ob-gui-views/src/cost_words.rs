//! The words of a set of CI and token totals, shared by the screens that summarise work.

use ob_proto::gui::{CostTotals, Figure};

use crate::perf_fmt::{duration, usd};

const MISSING: &str = "not recorded";
const UNPRICED: &str = "not priced";

/// The CI figure's name: it is what the runners' list prices say, not a bill.
pub(crate) const CI_COST: &str = "CI cost (list-price estimate)";

pub(crate) fn money(value: Option<&Figure>, unpriced: bool) -> String {
    let absent = if unpriced { UNPRICED } else { MISSING };

    value.map_or_else(|| absent.to_owned(), |value| usd(value.get()))
}

pub(crate) fn time(value: Option<&Figure>) -> String {
    value.map_or_else(|| MISSING.to_owned(), |ms| duration(ms.get()))
}

/// Says that a sum left something out.
fn marked(text: String, short: bool) -> String {
    if short {
        format!("{text} (partial)")
    } else {
        text
    }
}

/// CI cost, token cost, their total and the total time, each by its name. With nothing to show each is "not recorded".
pub(crate) fn rows(found: Option<&CostTotals>) -> [(&'static str, String); 4] {
    let found = found.copied().unwrap_or_default();

    [
        (CI_COST, money(found.ci_usd.as_ref(), found.ci_unpriced)),
        (
            "Token cost",
            money(found.token_usd.as_ref(), found.token_unpriced),
        ),
        (
            "Total cost",
            marked(
                money(
                    found.usd.as_ref(),
                    found.ci_unpriced || found.token_unpriced,
                ),
                found.cost_partial && found.usd.is_some(),
            ),
        ),
        (
            "Total time",
            marked(
                time(found.ms.as_ref()),
                found.time_partial && found.ms.is_some(),
            ),
        ),
    ]
}

/// The four on one line.
pub(crate) fn line(found: Option<&CostTotals>) -> String {
    let [ci, tokens, cost, time] = rows(found).map(|(_, value)| value);

    format!(
        "CI est. {ci} \u{b7} token cost {tokens} \u{b7} total cost {cost} \u{b7} total time {time}"
    )
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::nothing(None, ["not recorded", "not recorded", "not recorded", "not recorded"])]
    #[case::no_ci(
        Some(r#"{"tokenUsd":3.5,"usd":3.5,"agentMs":60000,"ms":60000,"costPartial":true,"timePartial":true}"#),
        ["not recorded", "$3.50", "$3.50 (partial)", "1m00s (partial)"]
    )]
    #[case::unpriced(
        Some(r#"{"ciUnpriced":true,"costPartial":true}"#),
        ["not priced", "not recorded", "not priced", "not recorded"]
    )]
    fn an_absent_part_is_said_and_a_short_total_marked(
        #[case] totals: Option<&str>,
        #[case] want: [&str; 4],
    ) {
        let totals: Option<CostTotals> =
            totals.map(|text| serde_json::from_str(text).expect("totals"));

        assert_eq!(rows(totals.as_ref()).map(|(_, value)| value), want);
    }
}
