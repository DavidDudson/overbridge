//! One armada to its mother ship.

use std::collections::BTreeMap;

use ob_proto::gui::{Armada, ArmadaItem, ArmadaStatus, Armadas};
use ob_state::Stage;

use super::{Mother, Ship, race_of};
use crate::body::Body;
use crate::craft::Race;

/// A server without the view gives no mother ships.
pub(super) fn mothers(
    armadas: Option<&Armadas>,
    ships: &[Ship],
    pins: &BTreeMap<String, Race>,
) -> Vec<Mother> {
    let by_ws: BTreeMap<&str, &Ship> = ships.iter().map(|ship| (ship.ws.as_str(), ship)).collect();
    armadas
        .into_iter()
        .flat_map(|view| &view.armadas)
        .filter_map(|armada| mother(armada, &by_ws, pins))
        .collect()
}

/// She waits at her least advanced item's body. With no item in flight she is not there, unless the last one merged.
fn mother(
    armada: &Armada,
    ships: &BTreeMap<&str, &Ship>,
    pins: &BTreeMap<String, Race>,
) -> Option<Mother> {
    let open =
        |item: &&ArmadaItem| !matches!(item.status, ArmadaStatus::Merged | ArmadaStatus::Dropped);
    let finished = !armada.items.iter().any(|item| open(&item))
        && armada
            .items
            .iter()
            .any(|item| item.status == ArmadaStatus::Merged);
    let flying: Vec<(&ArmadaItem, &Ship, Body)> = armada
        .items
        .iter()
        .filter(open)
        .filter_map(|item| {
            let ship = *ships.get(item.workspace.as_deref()?)?;
            Some((item, ship, ship.place.body()?))
        })
        .collect();
    let (repo, body) = if finished {
        (&armada.items.first()?.repo, Body::Merge)
    } else {
        let (item, _, body) = flying.iter().min_by_key(|(_, ship, _)| rank(ship.stage))?;
        (&item.repo, *body)
    };

    Some(Mother {
        armada: armada.name.clone(),
        race: race_of(repo, pins),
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
