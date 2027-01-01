//! The pull requests picked for work rows. The boards and lists read them light; only an open one is
//! read in full, and kept in `<meta>/pr-detail.json` while it is unchanged, longer than a list is held.

use std::collections::{BTreeMap, HashMap};

use serde_json::Value;

use crate::worklist_board::Ctx;
use crate::worklist_pr::{BATCH, rate_limited, read_pulls, text};

/// Checks and reviews change without moving `updatedAt`, so a held detail ages out.
const TTL_MS: i64 = 5 * 60_000;

/// A picked pull request: its repo and its light node.
pub(crate) type Pick = (String, Value);

pub(crate) type Details = HashMap<(String, u64), Value>;

/// The repo and number of a pick.
pub(crate) fn id_of(pick: &Pick) -> Option<(String, u64)> {
    Some((pick.0.clone(), pick.1.get("number")?.as_u64()?))
}

/// Each pick as far as a row needs it, and why some could not be read.
///
/// # Errors
///
/// Returns why a read was rate limited.
pub(crate) fn read<'a>(
    ctx: &Ctx<'_>,
    picks: impl Iterator<Item = &'a Pick>,
) -> Result<(Details, Option<String>), String> {
    let store = ctx.values.beside("pr-detail.json");
    let now = (ctx.now)();
    let young = store.young_all(TTL_MS, now);
    let mut details = Details::new();
    let mut wanted: BTreeMap<String, BTreeMap<u64, String>> = BTreeMap::new();

    for pick in picks {
        let Some(id) = id_of(pick) else {
            continue;
        };
        let light = &pick.1;
        // a merged PR needs only its link, which entries stored before the light fields had one lack
        if text(light, "/state").as_deref() != Some("OPEN") && text(light, "/url").is_some() {
            details.insert(id, light.clone());
            continue;
        }
        let key = format!(
            "{}#{}@{}",
            id.0,
            id.1,
            text(light, "/updatedAt").unwrap_or_default()
        );
        let held = young(&key).and_then(|held| serde_json::from_str(&held).ok());

        match held {
            Some(pr) => {
                details.insert(id, pr);
            }
            None => {
                wanted.entry(id.0).or_default().insert(id.1, key);
            }
        }
    }
    let mut failure = None;
    let mut fresh = Vec::new();

    let batches = wanted.iter().flat_map(|(slug, asked)| {
        let numbers: Vec<u64> = asked.keys().copied().collect();

        numbers
            .chunks(BATCH)
            .map(|batch| (slug, asked, batch.to_vec()))
            .collect::<Vec<_>>()
    });

    for (slug, asked, batch) in batches {
        let pulls = match read_pulls(ctx, slug, &batch) {
            Ok(pulls) => pulls,
            Err(why) if rate_limited(&why) => return Err(why),
            Err(why) => {
                failure = Some(why);
                continue;
            }
        };

        for (number, pr) in pulls {
            if let Some(key) = asked.get(&number) {
                fresh.push((key.clone(), pr.to_string()));
            }
            details.insert((slug.clone(), number), pr);
        }
    }

    if !fresh.is_empty() {
        store.store_all(fresh, now, TTL_MS);
    }

    Ok((details, failure))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;
    use crate::worklist_board::{Out, Runner};
    use crate::worklist_values::Values;

    /// Every PR asked for is pull request 7.
    #[derive(Default)]
    struct Detail(RefCell<Vec<String>>);

    impl Runner for Detail {
        fn run(&self, cmd: &[String]) -> Out {
            self.0.borrow_mut().push(cmd.join(" "));

            Out {
                ok: true,
                stdout: r#"{"data":{"repository":{"p7":{"number":7}}}}"#.to_owned(),
                stderr: String::new(),
            }
        }
    }

    fn pick(state: &str, updated: &str) -> Pick {
        let light = json!({ "number": 7, "url": "u", "state": state, "updatedAt": updated });

        ("acme/lib".to_owned(), light)
    }

    #[rstest]
    #[case::held("OPEN", "a", 2_000, false, 0)]
    #[case::moved("OPEN", "b", 2_000, false, 1)]
    #[case::aged("OPEN", "a", 1_000 + TTL_MS, false, 1)]
    #[case::forced("OPEN", "a", 2_000, true, 1)]
    #[case::merged("MERGED", "b", 2_000, false, 0)]
    fn a_detail_is_read_again_only_when_it_may_have_changed(
        #[case] state: &str,
        #[case] updated: &str,
        #[case] later: i64,
        #[case] forced: bool,
        #[case] reads: usize,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let runner = Detail::default();
        let read_at = |at: i64, forced: bool, pick: &Pick| {
            let values = Values::new(dir.path()).forced(forced);
            let ctx = Ctx {
                bots: crate::testkit_bots::BOTS,
                runner: &runner,
                values: &values,
                vars: &|_| None,
                now: &|| at,
            };

            read(&ctx, std::iter::once(pick)).unwrap().0.len()
        };

        read_at(1_000, false, &pick("OPEN", "a"));
        runner.0.borrow_mut().clear();
        let rows = read_at(later, forced, &pick(state, updated));
        let asked = runner.0.borrow();

        assert_eq!(
            (
                rows,
                asked.len(),
                asked.iter().all(|cmd| cmd.contains("name=lib"))
            ),
            (1, reads, true)
        );
    }
}
