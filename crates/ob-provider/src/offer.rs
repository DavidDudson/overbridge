//! What a project is offered. A tool or skill that no provider names is always offered. This only narrows what is
//! listed: nothing here refuses a call.

use std::collections::BTreeSet;

use crate::{Activation, Provider, Registry, Source};

/// Whether every provider naming `item` is one `off` says is off; false when none names it.
fn withheld(
    providers: &[Provider],
    named: fn(&Provider) -> &'static [&'static str],
    item: &str,
    off: impl Fn(&str) -> bool,
) -> bool {
    let mut naming = providers
        .iter()
        .filter(|provider| named(provider).contains(&item))
        .peekable();

    naming.peek().is_some() && naming.all(|provider| off(provider.id))
}

/// The tools no checkout has an active provider for; none when there is no checkout to judge by.
#[must_use]
pub fn withheld_tools(registry: Registry, checkouts: &[Vec<Activation>]) -> BTreeSet<&'static str> {
    if checkouts.is_empty() {
        return BTreeSet::new();
    }

    let inactive = |id: &str| {
        !checkouts
            .iter()
            .flatten()
            .any(|row| row.id == id && row.active)
    };

    registry
        .providers()
        .iter()
        .flat_map(|provider| provider.facts.tools)
        .copied()
        .filter(|tool| withheld(registry.providers(), |one| one.facts.tools, tool, inactive))
        .collect()
}

/// Each skill whose providers the config turns off, with the id of one of them.
///
/// A provider that is merely not detected keeps its skills: a skill's own guard reads the diff, which shows more than the markers do.
#[must_use]
pub fn disabled_skills(
    registry: Registry,
    checkout: &[Activation],
) -> Vec<(&'static str, &'static str)> {
    let off = |id: &str| {
        checkout
            .iter()
            .any(|row| row.id == id && !row.active && row.source != Source::Default)
    };

    registry
        .providers()
        .iter()
        .flat_map(|provider| {
            provider
                .facts
                .skills
                .iter()
                .map(|skill| (*skill, provider.id))
        })
        .filter(|(skill, _)| withheld(registry.providers(), |one| one.facts.skills, skill, off))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Facts, Kind};

    const fn provider(id: &'static str, facts: &Facts) -> Provider {
        Provider {
            id,
            kind: Kind::Language,
            detect: &[],
            requires: &[],
            section: None,
            facts: *facts,
        }
    }

    const FACTS: Facts = Facts {
        programs: &[],
        tools: &["shared"],
        skills: &["review"],
        ..Facts::NONE
    };

    const PROVIDERS: Registry = crate::registry![
        provider("a", &FACTS),
        provider(
            "b",
            &Facts {
                tools: &["shared", "only-b"],
                ..Facts::NONE
            },
        ),
    ];

    const fn row(id: &'static str, active: bool, source: Source) -> Activation {
        Activation {
            id,
            kind: Kind::Language,
            active,
            source,
            marker: None,
            refused: false,
        }
    }

    #[test]
    fn a_tool_is_withheld_only_when_no_checkout_has_a_provider_for_it() {
        let on = |id| row(id, true, Source::Detected);
        let off = |id| row(id, false, Source::Default);
        let cases: [(Vec<Vec<Activation>>, &[&str]); 4] = [
            (vec![], &[]),
            (vec![vec![off("a"), off("b")]], &["only-b", "shared"]),
            (vec![vec![on("a"), off("b")]], &["only-b"]),
            (vec![vec![off("a"), off("b")], vec![off("a"), on("b")]], &[]),
        ];

        for (checkouts, want) in cases {
            let got: Vec<_> = withheld_tools(PROVIDERS, &checkouts).into_iter().collect();

            assert_eq!(got, want);
        }
    }

    #[test]
    fn a_skill_is_disabled_by_config_and_not_by_a_missing_marker() {
        let cases: [(Activation, &[(&str, &str)]); 3] = [
            (row("a", false, Source::Default), &[]),
            (row("a", true, Source::Root), &[]),
            (row("a", false, Source::Root), &[("review", "a")]),
        ];

        for (activation, want) in cases {
            assert_eq!(disabled_skills(PROVIDERS, &[activation]), want);
        }
    }
}
