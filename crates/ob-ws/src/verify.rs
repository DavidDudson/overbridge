//! After a tab opened or a pane restarted, make sure the agent really runs (`src/agent-verify.ts`). The process and the clock are
//! injected, so the loop is tested without waiting.

/// How long a new agent has to come up (a burst of starts under load is slow, not broken).
pub const AGENT_UP_MS: u64 = 60_000;

/// How long it must stay up to count as started.
pub const AGENT_STABLE_MS: u64 = 2_000;

const POLL_MS: u64 = 500;

/// The agent's supervisor and the agent's process are both running; the clock to wait by.
#[derive(Clone, Copy)]
pub struct Watch<'watch> {
    pub up: &'watch dyn Fn() -> bool,
    pub now: &'watch dyn Fn() -> u64,
    pub sleep: &'watch dyn Fn(u64),
}

impl std::fmt::Debug for Watch<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Watch").finish_non_exhaustive()
    }
}

/// Wait until the agent has been running for `AGENT_STABLE_MS` without a break; false when `AGENT_UP_MS` passes first.
#[must_use]
pub fn agent_came_up(watch: &Watch<'_>) -> bool {
    let deadline = (watch.now)().saturating_add(AGENT_UP_MS);
    let mut up_since: Option<u64> = None;

    while (watch.now)() < deadline {
        let now = (watch.now)();

        up_since = (watch.up)().then(|| up_since.unwrap_or(now));

        if up_since.is_some_and(|since| now.saturating_sub(since) >= AGENT_STABLE_MS) {
            return true;
        }
        (watch.sleep)(POLL_MS);
    }

    false
}

/// What to do when the agent does not come up.
pub struct Recovery<'recovery> {
    /// Open Claude's pane again with the first message it lost; false when it could not be.
    pub reopen: &'recovery dyn Fn(Option<&str>) -> bool,
    /// How many times to reopen a pane that never came up before giving up.
    pub retries: u32,
    pub log: &'recovery dyn Fn(&str),
}

impl std::fmt::Debug for Recovery<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Recovery")
            .field("retries", &self.retries)
            .finish_non_exhaustive()
    }
}

/// The agent never started, though its tab is open: a tab with only the top bar looks like a working workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotStarted {
    ws: String,
}

impl std::fmt::Display for NotStarted {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ws = &self.ws;

        write!(
            out,
            "{ws}'s agent did not start. Its tab is open with no agent. Run `overbridge relaunch {ws} --fresh --force`, or open the pane's log with `overbridge tab {ws}`"
        )
    }
}

impl std::error::Error for NotStarted {}

/// Make sure `ws`'s agent runs: it came up, or its pane is opened again up to `retries` times.
///
/// # Errors
/// [`NotStarted`] when it never did.
pub fn require_agent(
    ws: &str,
    watch: &Watch<'_>,
    recovery: &Recovery<'_>,
    prompt: Option<&str>,
) -> Result<(), NotStarted> {
    for attempt in 0..=recovery.retries {
        if agent_came_up(watch) {
            return Ok(());
        }

        if attempt >= recovery.retries {
            break;
        }
        (recovery.log)(&format!(
            "{ws}'s agent did not come up. Opening its pane again ({}/{})",
            attempt.saturating_add(1),
            recovery.retries
        ));

        if !(recovery.reopen)(prompt) {
            (recovery.log)(&format!("{ws}: could not reopen the agent pane"));
        }
    }

    Err(NotStarted { ws: ws.to_owned() })
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use pretty_assertions::assert_eq;

    use super::{AGENT_STABLE_MS, AGENT_UP_MS, Recovery, Watch, agent_came_up, require_agent};

    /// A clock that moves only when slept on, and an agent that is up during `windows` (start, end) in clock ms.
    struct World {
        clock: Cell<u64>,
        windows: RefCell<Vec<(u64, u64)>>,
    }

    impl World {
        fn new(windows: &[(u64, u64)]) -> Self {
            Self {
                clock: Cell::new(0),
                windows: RefCell::new(windows.to_vec()),
            }
        }

        fn is_up(&self) -> bool {
            let at = self.clock.get();

            self.windows
                .borrow()
                .iter()
                .any(|(from, to)| *from <= at && at < *to)
        }
    }

    fn came_up(world: &World) -> bool {
        let (up, now) = (|| world.is_up(), || world.clock.get());
        let sleep = |ms: u64| world.clock.set(world.clock.get().saturating_add(ms));

        agent_came_up(&Watch {
            up: &up,
            now: &now,
            sleep: &sleep,
        })
    }

    #[test]
    fn an_agent_up_for_two_seconds_counts() {
        assert!(came_up(&World::new(&[(1_000, AGENT_UP_MS)])));
    }

    #[test]
    fn a_blip_shorter_than_the_stable_time_resets_it() {
        let blips: Vec<(u64, u64)> = (0..30_u64)
            .map(|slot| {
                (
                    slot.saturating_mul(2_000),
                    slot.saturating_mul(2_000)
                        .saturating_add(AGENT_STABLE_MS - 500),
                )
            })
            .collect();

        assert!(!came_up(&World::new(&blips)));
    }

    #[test]
    fn an_agent_that_never_starts_times_out() {
        assert!(!came_up(&World::new(&[])));
    }

    #[test]
    fn a_pane_that_never_came_up_is_reopened_with_its_prompt_then_the_start_fails() {
        let world = World::new(&[]);
        let (up, now) = (|| world.is_up(), || world.clock.get());
        let sleep = |ms: u64| world.clock.set(world.clock.get().saturating_add(ms));
        let lines = RefCell::new(Vec::new());
        let prompts = RefCell::new(Vec::new());
        let log = |text: &str| lines.borrow_mut().push(text.to_owned());
        let reopen = |prompt: Option<&str>| {
            prompts.borrow_mut().push(prompt.map(str::to_owned));
            false
        };
        let got = require_agent(
            "w1",
            &Watch {
                up: &up,
                now: &now,
                sleep: &sleep,
            },
            &Recovery {
                reopen: &reopen,
                retries: 2,
                log: &log,
            },
            Some("go"),
        )
        .map_err(|fault| fault.to_string());

        assert_eq!(
            got,
            Err("w1's agent did not start. Its tab is open with no agent. Run `overbridge relaunch w1 --fresh --force`, or open the pane's log with `overbridge tab w1`".to_owned())
        );
        assert_eq!(
            *prompts.borrow(),
            [Some("go".to_owned()), Some("go".to_owned())]
        );
        assert_eq!(
            *lines.borrow(),
            [
                "w1's agent did not come up. Opening its pane again (1/2)",
                "w1: could not reopen the agent pane",
                "w1's agent did not come up. Opening its pane again (2/2)",
                "w1: could not reopen the agent pane",
            ]
        );
    }

    #[test]
    fn a_reopened_pane_that_comes_up_is_a_success() {
        let world = World::new(&[]);
        let (up, now) = (|| world.is_up(), || world.clock.get());
        let sleep = |ms: u64| world.clock.set(world.clock.get().saturating_add(ms));
        let reopen = |_prompt: Option<&str>| {
            let at = world.clock.get();
            world
                .windows
                .borrow_mut()
                .push((at, at.saturating_add(AGENT_UP_MS)));
            true
        };
        let log = |_text: &str| {};

        assert_eq!(
            require_agent(
                "w1",
                &Watch {
                    up: &up,
                    now: &now,
                    sleep: &sleep
                },
                &Recovery {
                    reopen: &reopen,
                    retries: 2,
                    log: &log
                },
                None
            ),
            Ok(())
        );
    }
}
