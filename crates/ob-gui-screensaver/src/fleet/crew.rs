//! Which race each armada flies, so no two look alike.

use std::collections::BTreeMap;

use ob_proto::gui::{Armada, Armadas};

use super::race_of;
use crate::craft::Race;

/// Each armada's race, by its name. It takes its first item's repo's race when no other armada flies it, else the next
/// one free. Past `Race::ALL` armadas, races go round again, each flown once more before any is flown a third time.
pub(super) fn races<'view>(
    armadas: Option<&'view Armadas>,
    pins: &BTreeMap<String, Race>,
) -> BTreeMap<&'view str, Race> {
    let mut by_name: Vec<&Armada> = armadas.into_iter().flat_map(|view| &view.armadas).collect();
    // the view's order is not promised, and it must not decide who gets which race
    by_name.sort_by(|one, other| one.name.cmp(&other.name));
    by_name
        .into_iter()
        .fold(BTreeMap::new(), |mut taken, armada| {
            let liked = armada.items.first().map_or_else(
                || race_of(&armada.name, pins),
                |item| race_of(&item.repo, pins),
            );
            let race = least_flown(liked, &taken);
            taken.insert(armada.name.as_str(), race);
            taken
        })
}

/// The first of the least flown races, counting round from `liked`.
fn least_flown(liked: Race, taken: &BTreeMap<&str, Race>) -> Race {
    let from = Race::ALL
        .iter()
        .position(|race| *race == liked)
        .unwrap_or(0);
    Race::ALL
        .iter()
        .cycle()
        .skip(from)
        .take(Race::ALL.len())
        .copied()
        .min_by_key(|race| taken.values().filter(|flown| *flown == race).count())
        .unwrap_or(liked)
}

/// The race of each workspace an armada holds.
pub(super) fn aboard<'view>(
    armadas: Option<&'view Armadas>,
    races: &BTreeMap<&str, Race>,
) -> BTreeMap<&'view str, Race> {
    armadas
        .into_iter()
        .flat_map(|view| &view.armadas)
        .filter_map(|armada| Some((armada, *races.get(armada.name.as_str())?)))
        .flat_map(|(armada, race)| {
            armada
                .items
                .iter()
                .filter_map(move |item| Some((item.workspace.as_deref()?, race)))
        })
        .collect()
}
