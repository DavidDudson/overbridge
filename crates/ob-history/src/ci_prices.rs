//! What a CI job costs at GitHub's list price for standard hosted runners.

use std::time::Duration;

use serde::Deserialize;

use crate::ordered::Ordered;

/// One runner label's price.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunnerRate {
    pub usd_per_minute: f64,
    /// vCPUs on a private repo.
    pub vcpus: u32,
    /// vCPUs on a public repo, when it differs.
    pub public_vcpus: Option<u32>,
}

const fn rate(usd_per_minute: f64, vcpus: u32, public_vcpus: u32) -> RunnerRate {
    RunnerRate {
        usd_per_minute,
        vcpus,
        public_vcpus: Some(public_vcpus),
    }
}

/// GitHub's standard runners, from its runner pricing and hosted runner docs (read 2026-12-30).
const DEFAULTS: &[(&[&str], RunnerRate)] = &[
    (&["ubuntu-slim"], rate(0.002, 1, 1)),
    (
        &[
            "ubuntu-latest",
            "ubuntu-22.04",
            "ubuntu-24.04",
            "ubuntu-26.04",
        ],
        rate(0.006, 2, 4),
    ),
    (
        &["ubuntu-22.04-arm", "ubuntu-24.04-arm", "ubuntu-26.04-arm"],
        rate(0.005, 2, 4),
    ),
    (
        &[
            "windows-latest",
            "windows-2022",
            "windows-2025",
            "windows-2025-vs2026",
        ],
        rate(0.010, 2, 4),
    ),
    (
        &["windows-11-arm", "windows-11-vs2026-arm"],
        rate(0.010, 2, 4),
    ),
    (
        &["macos-latest", "macos-15", "macos-26", "xcode-27"],
        rate(0.062, 3, 3),
    ),
    (&["macos-15-intel", "macos-26-intel"], rate(0.062, 4, 4)),
];

/// Who can see the repo a job ran for, which decides a standard runner's size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
    Public,
    Private,
}

/// The estimated list price of one job.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Estimate {
    pub vcpu_minutes: u64,
    pub usd: f64,
}

/// One job's minutes and, when its runner has a rate, its estimate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JobCost {
    /// The duration rounded up to a whole minute; 0 on a self-hosted runner.
    pub billed_minutes: u32,
    /// None means not priced, which is never the same as free.
    pub estimate: Option<Estimate>,
}

/// The root config's `runner-rates`, which replace or add to the built-in labels.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct RunnerRates(Ordered<RunnerRate>);

impl RunnerRates {
    /// The rate of one runner label: the config's, else the built-in one. Case is ignored.
    #[must_use]
    pub fn rate_for(&self, label: &str) -> Option<RunnerRate> {
        let configured = self
            .0
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(label))
            .map(|(_, rate)| *rate);
        configured.or_else(|| {
            DEFAULTS
                .iter()
                .find(|(labels, _)| labels.iter().any(|key| key.eq_ignore_ascii_case(label)))
                .map(|(_, rate)| *rate)
        })
    }

    /// The cost of a job that ran for `took` on a runner with these labels.
    #[must_use]
    pub fn job_cost(&self, labels: &[&str], took: Duration, repo: Visibility) -> JobCost {
        if labels
            .iter()
            .any(|label| label.eq_ignore_ascii_case("self-hosted"))
        {
            return JobCost {
                billed_minutes: 0,
                estimate: Some(Estimate {
                    vcpu_minutes: 0,
                    usd: 0.0,
                }),
            };
        }
        let whole = took
            .as_secs()
            .saturating_add(u64::from(took.subsec_nanos() > 0));
        let billed_minutes = u32::try_from(whole.div_ceil(60)).unwrap_or(u32::MAX);
        // A hosted job names one label; several select something this table cannot know.
        let rate = match labels {
            [label] => self.rate_for(label),
            _ => None,
        };
        let estimate = rate.map(|rate| {
            let vcpus = match repo {
                Visibility::Public => rate.public_vcpus.unwrap_or(rate.vcpus),
                Visibility::Private => rate.vcpus,
            };
            Estimate {
                vcpu_minutes: u64::from(billed_minutes).saturating_mul(u64::from(vcpus)),
                usd: f64::from(billed_minutes) * rate.usd_per_minute,
            }
        });
        JobCost {
            billed_minutes,
            estimate,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn configured() -> RunnerRates {
        serde_json::from_str(
            r#"{"ubuntu-latest":{"usdPerMinute":0.5,"vcpus":8},"Big-Box":{"usdPerMinute":0.25,"vcpus":16}}"#,
        )
        .unwrap()
    }

    fn cost(billed_minutes: u32, vcpu_minutes: u64, usd: f64) -> JobCost {
        JobCost {
            billed_minutes,
            estimate: Some(Estimate { vcpu_minutes, usd }),
        }
    }

    #[rstest]
    #[case::linux_private("ubuntu-24.04", 61, Visibility::Private, (2, 4, 0.012))]
    #[case::linux_public("ubuntu-24.04", 60, Visibility::Public, (1, 4, 0.006))]
    #[case::slim("ubuntu-slim", 1, Visibility::Public, (1, 1, 0.002))]
    #[case::arm("ubuntu-24.04-arm", 120, Visibility::Private, (2, 4, 0.010))]
    #[case::windows("Windows-Latest", 60, Visibility::Private, (1, 2, 0.010))]
    #[case::mac_arm("macos-latest", 60, Visibility::Private, (1, 3, 0.062))]
    #[case::mac_intel("macos-15-intel", 60, Visibility::Public, (1, 4, 0.062))]
    #[case::no_time("ubuntu-latest", 0, Visibility::Private, (0, 0, 0.0))]
    fn standard_runners_are_priced_by_the_whole_minute(
        #[case] label: &str,
        #[case] secs: u64,
        #[case] repo: Visibility,
        #[case] want: (u32, u64, f64),
    ) {
        let got = RunnerRates::default().job_cost(&[label], Duration::from_secs(secs), repo);
        assert_eq!(got, cost(want.0, want.1, want.2));
    }

    #[rstest]
    #[case::larger(&["ubuntu-latest-8-cores"])]
    #[case::mac_large(&["macos-latest-large"])]
    #[case::unknown(&["my-runner"])]
    #[case::several(&["ubuntu-latest", "gpu"])]
    #[case::none(&[])]
    fn an_unknown_runner_is_not_priced(#[case] labels: &[&str]) {
        let got =
            RunnerRates::default().job_cost(labels, Duration::from_secs(90), Visibility::Private);
        assert_eq!(
            got,
            JobCost {
                billed_minutes: 2,
                estimate: None
            }
        );
    }

    #[test]
    fn a_self_hosted_job_is_zero() {
        let got = RunnerRates::default().job_cost(
            &["self-hosted", "ubuntu-latest"],
            Duration::from_secs(600),
            Visibility::Private,
        );
        assert_eq!(got, cost(0, 0, 0.0));
    }

    #[rstest]
    #[case::replaced("ubuntu-latest", 8, 0.5)]
    #[case::added("big-box", 16, 0.25)]
    #[case::kept("ubuntu-slim", 1, 0.002)]
    fn configured_rates_replace_or_add_labels(
        #[case] label: &str,
        #[case] vcpu_minutes: u64,
        #[case] usd: f64,
    ) {
        let got = configured().job_cost(&[label], Duration::from_secs(30), Visibility::Public);
        assert_eq!(got, cost(1, vcpu_minutes, usd));
    }
}
