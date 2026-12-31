//! Shares from cumulative engine time, for the drivers that count it per client: amdgpu's `fdinfo` and Apple's
//! `IORegistry`. A share is what a client's counter gained between two readings.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Client {
    pub card: String,
    pub engine: String,
    pub id: u64,
}

/// Each client's process and the nanoseconds its engine has run for it.
pub(super) type Reading = BTreeMap<Client, (u32, u64)>;

/// Each process's share between two readings `window` apart: on each card its busiest engine, summed over the cards.
/// A client only the second reading holds counts as idle.
pub(super) fn shares(before: &Reading, after: &Reading, window: Duration) -> BTreeMap<u32, f64> {
    let engines = after
        .iter()
        .fold(BTreeMap::new(), |mut engines, (client, &(pid, total))| {
            let gained = before
                .get(client)
                .map_or(0, |&(_, earlier)| total.saturating_sub(earlier));
            let percent = Duration::from_nanos(gained).as_secs_f64() / window.as_secs_f64() * 100.0;
            *engines
                .entry((pid, client.card.as_str(), client.engine.as_str()))
                .or_insert(0.0) += percent;
            engines
        });
    let cards = engines.into_iter().fold(
        BTreeMap::new(),
        |mut cards, ((pid, card, _), percent): (_, f64)| {
            let busiest: &mut f64 = cards.entry((pid, card)).or_insert(0.0);
            *busiest = busiest.max(percent.min(100.0));
            cards
        },
    );

    cards
        .into_iter()
        .fold(BTreeMap::new(), |mut shares, ((pid, _), percent)| {
            *shares.entry(pid).or_insert(0.0) += percent;
            shares
        })
}

/// Every amdgpu client of the processes under `proc` that may be read: this user's, without root. A client that two
/// processes hold counts for the higher pid, the one it was handed to.
pub(super) fn fdinfo(proc: &Path) -> Reading {
    let mut pids: Vec<u32> = entries(proc).collect();
    pids.sort_unstable();

    pids.into_iter()
        .flat_map(|pid| {
            let dir = proc.join(pid.to_string());
            entries(&dir.join("fd"))
                .filter(move |fd| {
                    fs::read_link(dir.join("fd").join(fd.to_string()))
                        .is_ok_and(|target| target.starts_with("/dev/dri"))
                })
                .filter_map(move |fd| {
                    let file = proc
                        .join(pid.to_string())
                        .join("fdinfo")
                        .join(fd.to_string());
                    fs::read_to_string(file).ok()
                })
                .flat_map(move |text| {
                    amdgpu_engines(&text)
                        .into_iter()
                        .map(move |(client, ns)| (client, (pid, ns)))
                })
        })
        .collect()
}

/// The numbered entries of a folder; none where it may not be read.
fn entries(dir: &Path) -> impl Iterator<Item = u32> + use<> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
}

fn amdgpu_engines(text: &str) -> Vec<(Client, u64)> {
    let fields: BTreeMap<&str, &str> = text
        .lines()
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key, value.trim()))
        .collect();
    let id = fields.get("drm-client-id").and_then(|id| id.parse().ok());
    let Some(id) = id.filter(|_| fields.get("drm-driver") == Some(&"amdgpu")) else {
        return Vec::new();
    };
    let card = fields.get("drm-pdev").copied().unwrap_or_default();

    fields
        .iter()
        .filter_map(|(key, value)| {
            let engine = key.strip_prefix("drm-engine-")?;
            let ns = value.strip_suffix(" ns")?.parse().ok()?;
            let client = Client {
                card: card.to_owned(),
                engine: engine.to_owned(),
                id,
            };
            Some((client, ns))
        })
        .collect()
}

/// The clients in `ioreg -r -w0 -c AGXDeviceUserClient`. A node's properties come in no set order, and some macOS
/// versions put the time in a child node, which belongs to the process named above it.
pub(super) fn ioreg(text: &str) -> Reading {
    const CREATOR: &str = "\"IOUserClientCreator\" = \"pid ";
    const TIME: &str = "\"accumulatedGPUTime\"";

    text.split("+-o ")
        .scan(None, |owner, node| {
            let named = node
                .split_once(CREATOR)
                .and_then(|(_, rest)| number(rest, 10))
                .and_then(|pid| u32::try_from(pid).ok());
            *owner = named.or(*owner);
            Some((*owner, node))
        })
        .filter_map(|(owner, node)| {
            let pid = owner?;
            let id = number(node.split_once("id 0x")?.1, 16)?;
            let ns = node
                .split(TIME)
                .skip(1)
                .filter_map(|rest| number(rest.trim_start_matches([' ', '=']), 10))
                .reduce(u64::saturating_add)?;
            let client = Client {
                card: String::new(),
                engine: String::new(),
                id,
            };
            Some((client, (pid, ns)))
        })
        .collect()
}

/// The number `text` starts with.
fn number(text: &str, radix: u32) -> Option<u64> {
    let end = text.find(|ch: char| !ch.is_digit(radix));

    u64::from_str_radix(text.get(..end.unwrap_or(text.len()))?, radix).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn reading(clients: &[(&str, &str, u64, u32, u64)]) -> Reading {
        clients
            .iter()
            .map(|&(card, engine, id, pid, ns)| {
                let client = Client {
                    card: card.to_owned(),
                    engine: engine.to_owned(),
                    id,
                };
                (client, (pid, ns))
            })
            .collect()
    }

    #[test]
    fn a_share_is_the_busiest_engine_of_each_card_summed_over_cards() {
        let before = reading(&[
            ("a", "gfx", 1, 7, 0),
            ("a", "gfx", 2, 7, 0),
            ("a", "dec", 1, 7, 0),
            ("b", "gfx", 3, 7, 0),
        ]);
        let after = reading(&[
            ("a", "gfx", 1, 7, 100_000_000),
            ("a", "gfx", 2, 7, 200_000_000),
            ("a", "dec", 1, 7, 250_000_000),
            ("b", "gfx", 3, 7, 50_000_000),
            ("a", "gfx", 4, 9, 900_000_000),
        ]);

        assert_eq!(
            shares(&before, &after, Duration::from_secs(1)),
            BTreeMap::from([(7, 35.0), (9, 0.0)])
        );
    }

    #[test]
    fn ioreg_clients_take_the_creators_pid_wherever_the_time_sits() {
        let text = r#"+-o AGXDeviceUserClient  <class AGXDeviceUserClient, id 0x100000a1, !registered>
    {
      "AppUsage" = ({"API"="Metal","lastSubmittedTime"=5,"accumulatedGPUTime"=40},{"API"="GL","accumulatedGPUTime"=2})
      "IOUserClientCreator" = "pid 403, WindowServer"
    }
+-o AGXDeviceUserClient  <class AGXDeviceUserClient, id 0x100000a2, !registered>
  | {
  |   "IOUserClientCreator" = "pid 71, Browser"
  | }
  +-o AppUsage  <class AppUsage, id 0x100000a3>
      {
        "accumulatedGPUTime" = 9
      }
+-o AGXDeviceUserClient  <class AGXDeviceUserClient, id 0x100000a4, !registered>
    {
      "IOUserClientCreator" = "pid 88, idle"
    }
"#;

        assert_eq!(
            ioreg(text),
            reading(&[("", "", 0x1000_00a1, 403, 42), ("", "", 0x1000_00a3, 71, 9),])
        );
    }
}
