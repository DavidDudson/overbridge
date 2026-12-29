//! One armada to its mother ship.

use std::collections::BTreeMap;

use ob_proto::gui::{Armada, ArmadaItem, ArmadaStatus, Armadas};
use ob_state::Stage;

use super::{Mother, Ship};
use crate::body::Body;
use crate::craft::Race;

/// A server without the view gives no mother ships.
pub(super) fn mothers(
    armadas: Option<&Armadas>,
    ships: &[Ship],
    races: &BTreeMap<&str, Race>,
) -> Vec<Mother> {
    let by_ws: BTreeMap<&str, &Ship> = ships.iter().map(|ship| (ship.ws.as_str(), ship)).collect();
    armadas
        .into_iter()
        .flat_map(|view| &view.armadas)
        .filter_map(|armada| mother(armada, &by_ws, *races.get(armada.name.as_str())?))
        .collect()
}

/// Whether the item is still in flight.
pub(super) const fn open(item: &ArmadaItem) -> bool {
    !matches!(item.status, ArmadaStatus::Merged | ArmadaStatus::Dropped)
}

/// She waits at her least advanced item's body. With no item in flight she is not there, unless the last one merged.
fn mother(armada: &Armada, ships: &BTreeMap<&str, &Ship>, race: Race) -> Option<Mother> {
    let finished = !armada.items.iter().any(open)
        && armada
            .items
            .iter()
            .any(|item| item.status == ArmadaStatus::Merged);
    let flying: Vec<(&ArmadaItem, &Ship, Body)> = armada
        .items
        .iter()
        .filter(|item| open(item))
        .filter_map(|item| {
            let ship = *ships.get(item.workspace.as_deref()?)?;
            Some((item, ship, ship.place.body()?))
        })
        .collect();
    let body = if finished {
        Body::Merge
    } else {
        flying.iter().min_by_key(|(_, ship, _)| rank(ship.stage))?.2
    };

    Some(Mother {
        armada: armada.name.clone(),
        race,
        body,
        escorts: flying
            .iter()
            .filter(|(_, _, at)| *at == body)
            .map(|(_, ship, _)| ship.ws.clone())
            .collect(),
        finished,
    })
}

fn rank(stage: Stage) -> Option<usize> {
    Stage::ALL.iter().position(|each| *each == stage)
}
