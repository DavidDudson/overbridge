//! The fleet: the server's views mapped to the ships the screensaver draws.
//!
//! No clock and no I/O, so the same views always give the same fleet. A view or field the server does not send falls
//! back to what the others say.

mod crew;
mod mother;
mod ship;

use std::collections::BTreeMap;

use ob_proto::gui::check_queue::CheckQueue;
use ob_proto::gui::perf::Procs;
use ob_proto::gui::{Armadas, Departure, Departures, Sidebar};
use ob_state::Stage;

use crate::body::Body;
use crate::craft::Race;

/// The views a fleet is built from. A view not read, or one the server does not serve, is `None`.
#[derive(Clone, Copy, Debug)]
pub struct Views<'views> {
    pub sidebar: &'views Sidebar,
    pub queue: Option<&'views CheckQueue>,
    pub procs: Option<&'views Procs>,
    pub armadas: Option<&'views Armadas>,
    pub departures: Option<&'views Departures>,
}

/// Where a ship flies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    At(Body),
    /// Syncing main or in conflict: it stays where it is. The body is for a ship with no earlier position.
    Hold(Body),
    /// Closed unmerged: it casts off and fades.
    CastOff,
}

impl Place {
    #[must_use]
    pub const fn body(self) -> Option<Body> {
        match self {
            Self::At(body) | Self::Hold(body) => Some(body),
            Self::CastOff => None,
        }
    }
}

/// What a ship is doing. When several apply, the first listed wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Merged,
    Closed,
    Iceboxed,
    NeedsYou,
    Blocked,
    Conflict,
    Fixing,
    Failing,
    OutOfUsage,
    Waiting,
    Working,
    Idle,
}

/// One workspace's ship.
#[derive(Clone, Debug, PartialEq)]
pub struct Ship {
    /// The workspace, which tells ships apart. It is not drawn.
    pub ws: String,
    /// The item's id, else the shortened workspace name.
    pub label: String,
    pub race: Race,
    /// Towed pods, one per extra repo.
    pub pods: Vec<Race>,
    /// Chevrons, one per extra layer of the tallest stack.
    pub chevrons: usize,
    pub stage: Stage,
    pub place: Place,
    pub status: Status,
    /// CPU load from 0 to 100; `None` without a sample.
    pub load: Option<f64>,
    /// Problems being fixed, one drone each.
    pub problems: u64,
}

/// An armada's mother ship.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mother {
    pub armada: String,
    pub race: Race,
    pub body: Body,
    /// The workspaces at her body; the rest fly free.
    pub escorts: Vec<String>,
    /// Every item merged, so she falls in.
    pub finished: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fleet {
    /// In sidebar order.
    pub ships: Vec<Ship>,
    pub mothers: Vec<Mother>,
    /// Why ships that are gone left; one with no entry just fades.
    pub departures: Vec<Departure>,
}

/// The fleet of `views`. `pins` fixes a repo's race, which an armada only prefers.
#[must_use]
pub fn fleet(views: &Views<'_>, pins: &BTreeMap<String, Race>) -> Fleet {
    let races = crew::races(views.armadas, pins);
    let ships = ship::ships(views, &crew::aboard(views.armadas, &races), pins);
    let mothers = mother::mothers(views.armadas, &ships, &races);
    let departures = views
        .departures
        .map_or_default(|view| view.departures.clone());

    Fleet {
        ships,
        mothers,
        departures,
    }
}

/// The repo's pinned race, else one fixed by its name, so adding a repo never changes another's.
#[must_use]
pub fn race_of(repo: &str, pins: &BTreeMap<String, Race>) -> Race {
    pins.get(repo).copied().unwrap_or_else(|| {
        // FNV-1a: the standard hasher may change between releases, and races must not
        let hash = repo.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
        let count = u64::try_from(Race::ALL.len()).unwrap_or(u64::MAX);
        let index = usize::try_from(hash.checked_rem(count).unwrap_or(0)).unwrap_or(0);
        Race::ALL.get(index).copied().unwrap_or(Race::Tallybacks)
    })
}
