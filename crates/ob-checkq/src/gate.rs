//! Whether a ticket may start now.

use crate::estimate::Estimate;
use crate::ticket::{QueueOverrides, Ticket, blockers_of, comparator_for, lane_busy};

/// What holds a ticket back, or `Start`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    Start,
    /// A ticket ahead that blocks this one has not started, so starting now would jump the queue.
    Queue,
    Lane,
    /// `max-parallel` runs are already going.
    Parallel,
    /// `heavy-max-parallel` heavy runs are already going.
    Heavy,
    Load,
    /// The CPU is busier than `max-cpu-percent`, or has not been sampled yet.
    Cpu,
    // The available memory less this check's recorded peak is under `heavy-memory-floor-mb`.
    Memory,
}

/// The `check-queue` settings the gate reads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    pub max_load_percent: f64,
    pub max_cpu_percent: f64,
    pub max_parallel: Option<usize>,
    pub heavy_max_parallel: usize,
    pub skip_queue_seconds: u64,
    /// How long the 1-minute load average takes to show most of a new run (`checkq.queue.load-settle`).
    pub load_settle_ms: u64,
    /// Passing runs of the exact command a skip needs, so one lucky run cannot send a slow check past the queue (`checkq.queue.skip-min-runs`).
    pub skip_min_runs: usize,
    /// `skip_queue_seconds` for heavy checks, from the root config only; 0 queues them all.
    pub heavy_skip_queue_seconds: u64,
    pub heavy_memory_floor_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Machine {
    pub load1: f64,
    pub cores: f64,
    /// How busy the CPU was over the last poll; none before a second sample.
    pub cpu_percent: Option<f64>,
    pub memory_available_bytes: Option<u64>,
    /// When the machine was read, in epoch milliseconds.
    pub now_ms: i64,
}

/// Whether the 1-minute load leaves room to start: under `percent` of `cores`.
#[must_use]
pub fn load_allows(load1: f64, cores: f64, percent: f64) -> bool {
    load1 < cores * percent / 100.0
}

/// The CPU use the gate compares: what was measured, plus one core per run too new to show in it.
#[must_use]
pub fn effective_cpu_percent(cpu_percent: f64, unsettled: f64, cores: f64) -> f64 {
    cpu_percent + unsettled * 100.0 / cores
}

#[must_use]
pub fn cpu_allows(cpu_percent: Option<f64>, unsettled: f64, cores: f64, percent: f64) -> bool {
    percent > 100.0
        || cpu_percent.is_some_and(|ch| effective_cpu_percent(ch, unsettled, cores) < percent)
}

/// The load that runs started in the last minute add but the 1-minute average does not show yet:
/// one core for a run that just started, less as the average catches up.
#[must_use]
pub fn unsettled_load(running: &[&Ticket], now_ms: i64, settle_ms: u64) -> f64 {
    let settle = f64::from(u32::try_from(settle_ms).unwrap_or(u32::MAX));

    running
        .iter()
        .map(|item| {
            let since = item.running_since_ms.unwrap_or(now_ms);
            let elapsed = u32::try_from(now_ms.saturating_sub(since).max(0)).unwrap_or(u32::MAX);
            (-f64::from(elapsed) / settle).exp()
        })
        .sum()
}

/// Whether a heavy ticket that has not started is held by `heavy-max-parallel` now.
#[must_use]
pub fn heavy_slot_full(live: &[Ticket], settings: &Settings) -> bool {
    settings.heavy_max_parallel > 0
        && live
            .iter()
            .filter(|item| item.is_heavy() && item.is_running())
            .count()
            >= settings.heavy_max_parallel
}

#[must_use]
pub fn memory_left(
    item: &Ticket,
    running: &[&Ticket],
    settings: &Settings,
    machine: &Machine,
) -> Option<u64> {
    let peak = item.peak_bytes.filter(|_| item.is_heavy())?;
    let settle = i64::try_from(settings.load_settle_ms).unwrap_or(i64::MAX);
    let unallocated = running
        .iter()
        .filter(|run| {
            machine
                .now_ms
                .saturating_sub(run.running_since_ms.unwrap_or(machine.now_ms))
                < settle
        })
        .filter_map(|run| run.peak_bytes)
        .fold(0_u64, u64::saturating_add);

    Some(
        machine
            .memory_available_bytes?
            .saturating_sub(unallocated)
            .saturating_sub(peak),
    )
}

#[must_use]
pub fn holds_heavy(item: &Ticket, live: &[Ticket], settings: &Settings, machine: &Machine) -> bool {
    let running: Vec<&Ticket> = live.iter().filter(|run| run.is_running()).collect();

    heavy_slot_full(live, settings)
        || is_lane_full(item, &running, settings)
        || (!running.is_empty() && is_memory_short(item, &running, settings, machine))
}

/// `max-parallel` is per lane: heavy runs do not use up a light run's slots, and light runs do not hold a heavy one back.
fn is_lane_full(item: &Ticket, running: &[&Ticket], settings: &Settings) -> bool {
    settings.max_parallel.is_some_and(|max| {
        running
            .iter()
            .filter(|run| run.is_heavy() == item.is_heavy())
            .count()
            >= max
    })
}

fn is_memory_short(
    item: &Ticket,
    running: &[&Ticket],
    settings: &Settings,
    machine: &Machine,
) -> bool {
    memory_left(item, running, settings, machine)
        .is_some_and(|left| left < settings.heavy_memory_floor_bytes)
}

/// Whether a check this quick starts at once instead of queueing. `run_ms` and `runs` are the exact command's own.
#[must_use]
pub fn skips_queue(estimate: Option<(u64, usize)>, settings: &Settings) -> bool {
    estimate.is_some_and(|(run_ms, runs)| {
        runs >= settings.skip_min_runs && run_ms < settings.skip_queue_seconds.saturating_mul(1_000)
    })
}

/// The run time under which a heavy check may skip the queue, in milliseconds; a repo file cannot raise it.
fn heavy_skip_limit_ms(settings: &Settings) -> u64 {
    settings
        .skip_queue_seconds
        .min(settings.heavy_skip_queue_seconds)
        .saturating_mul(1_000)
}

/// Whether a heavy run this long rules its command out of the skip; never while the skip is off.
#[must_use]
pub fn loses_heavy_skip(ran_ms: u64, settings: &Settings) -> bool {
    let limit = heavy_skip_limit_ms(settings);

    limit > 0 && ran_ms >= limit
}

/// Whether a heavy check starts past the queue, even with the heavy slot full.
///
/// A heavy command is bimodal (cached or a full compile), so every kept run must be quick. At most one
/// run over `heavy-max-parallel` starts this way, and never under the memory floor.
#[must_use]
pub fn heavy_skips_queue(
    past: Option<Estimate>,
    me: &Ticket,
    live: &[Ticket],
    settings: &Settings,
    machine: &Machine,
) -> bool {
    let running: Vec<&Ticket> = live.iter().filter(|run| run.is_running()).collect();
    let heavy = running.iter().filter(|run| run.is_heavy()).count();

    past.is_some_and(|past| {
        past.runs >= settings.skip_min_runs && past.max_ms < heavy_skip_limit_ms(settings)
    }) && (settings.heavy_max_parallel == 0 || heavy <= settings.heavy_max_parallel)
        && (running.is_empty() || !is_memory_short(me, &running, settings, machine))
}

/// Whether `me` may start now, given the live queue, or what holds it back.
#[must_use]
pub fn decide(
    me: &Ticket,
    live: &[Ticket],
    settings: &Settings,
    machine: &Machine,
    overrides: &QueueOverrides,
) -> Gate {
    if lane_busy(me, live) {
        return Gate::Lane;
    }

    let cmp = comparator_for(live, overrides);

    if !blockers_of(me, live, cmp, |item| {
        holds_heavy(item, live, settings, machine)
    })
    .iter()
    .all(|item| item.is_running())
    {
        return Gate::Queue;
    }

    // a higher class or a moved ticket can sort ahead of runs already going, so the caps count every run
    let running: Vec<&Ticket> = live.iter().filter(|item| item.is_running()).collect();

    cap_gate(me, &running, settings, machine)
}

fn cap_gate(me: &Ticket, running: &[&Ticket], settings: &Settings, machine: &Machine) -> Gate {
    if is_lane_full(me, running, settings) {
        return Gate::Parallel;
    }

    if me.is_heavy()
        && settings.heavy_max_parallel > 0
        && running.iter().filter(|item| item.is_heavy()).count() >= settings.heavy_max_parallel
    {
        return Gate::Heavy;
    }

    // outside load can stay high for hours, so an idle queue always starts one run
    if running.is_empty() {
        return Gate::Start;
    }

    if is_memory_short(me, running, settings, machine) {
        return Gate::Memory;
    }

    // the load average counts threads waiting on more than the CPU, so it only backs up the measured CPU use
    let unsettled = unsettled_load(running, machine.now_ms, settings.load_settle_ms);

    if !load_allows(
        machine.load1 + unsettled,
        machine.cores,
        settings.max_load_percent,
    ) {
        return Gate::Load;
    }

    if cpu_allows(
        machine.cpu_percent,
        unsettled,
        machine.cores,
        settings.max_cpu_percent,
    ) {
        Gate::Start
    } else {
        Gate::Cpu
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn settings() -> Settings {
        Settings {
            max_load_percent: 80.0,
            max_cpu_percent: 80.0,
            max_parallel: None,
            heavy_max_parallel: 0,
            skip_queue_seconds: 5,
            load_settle_ms: 60_000,
            heavy_memory_floor_bytes: 0,
            skip_min_runs: 3,
            heavy_skip_queue_seconds: 5,
        }
    }

    const IDLE: Machine = Machine {
        load1: 0.0,
        cores: 8.0,
        cpu_percent: Some(10.0),
        memory_available_bytes: None,
        now_ms: 0,
    };

    #[derive(Clone, Copy)]
    enum Kind {
        Waiting,
        WaitingHeavy,
        Running,
        RunningHeavy,
    }

    fn item(pid: i64, queued: i64, kind: Kind) -> Ticket {
        let running = matches!(kind, Kind::Running | Kind::RunningHeavy);
        let heavy = matches!(kind, Kind::WaitingHeavy | Kind::RunningHeavy);

        Ticket {
            pid,
            ws: "w".to_owned(),
            repo: "r".to_owned(),
            command: "c".to_owned(),
            queued_at_ms: queued,
            priority: None,
            rank: Some(0),
            icon: None,
            heavy: heavy.then_some(true),
            peak_bytes: None,
            run_pid: running.then_some(pid.saturating_add(1000)),
            running_since_ms: running.then_some(0),
            hold: None,
            lane: None,
            requeued_at_ms: None,
            armada: None,
            behind: None,
            kind: None,
        }
    }

    fn gate(me: &Ticket, live: &[Ticket], text: &Settings, msg: &Machine, now: i64) -> Gate {
        let at = Machine {
            now_ms: now,
            ..*msg
        };

        decide(me, live, text, &at, &QueueOverrides::new())
    }

    fn laned(ticket: Ticket, lane: &str) -> Ticket {
        Ticket {
            lane: Some(lane.to_owned()),
            ..ticket
        }
    }

    #[test]
    fn a_busy_lane_holds_its_next_ticket_and_lets_others_pass() {
        let running = laned(item(1, 1, Kind::Running), "a");
        let sibling = laned(item(2, 2, Kind::Waiting), "a");
        let other = laned(item(3, 3, Kind::Waiting), "b");
        let live = [running, sibling.clone(), other.clone()];
        let at = |me: &Ticket| decide(me, &live, &settings(), &IDLE, &QueueOverrides::new());

        assert_eq!((at(&sibling), at(&other)), (Gate::Lane, Gate::Start));
    }

    #[test]
    fn a_lane_starts_its_waiters_first_in_whatever_their_requeue() {
        let first = Ticket {
            requeued_at_ms: Some(9),
            armada: None,
            ..laned(item(1, 1, Kind::Waiting), "a")
        };
        let second = laned(item(2, 2, Kind::Waiting), "a");
        let live = [second.clone(), first.clone()];
        let at = |me: &Ticket| decide(me, &live, &settings(), &IDLE, &QueueOverrides::new());

        assert_eq!((at(&first), at(&second)), (Gate::Start, Gate::Lane));
    }

    #[test]
    fn a_requeued_ticket_sorts_behind_one_queued_while_it_waited() {
        let waited = Ticket {
            requeued_at_ms: Some(5),
            armada: None,
            ..item(1, 1, Kind::Waiting)
        };
        let later = item(2, 3, Kind::Waiting);
        let live = [waited.clone(), later.clone()];
        let at = |me: &Ticket| decide(me, &live, &settings(), &IDLE, &QueueOverrides::new());

        assert_eq!((at(&later), at(&waited)), (Gate::Start, Gate::Queue));
    }

    fn ranked(mut ticket: Ticket, rank: Option<u32>) -> Ticket {
        ticket.rank = rank;
        ticket
    }

    #[test]
    fn a_higher_class_queued_later_starts_first_until_an_override_moves_it() {
        let low = ranked(item(1, 1, Kind::Waiting), Some(1));
        let high = ranked(item(2, 2, Kind::Waiting), Some(0));
        let live = [low.clone(), high.clone()];
        let none = QueueOverrides::new();
        let moved = QueueOverrides::from([(crate::ticket::file_name(&high), 500_000_000_000_000)]);
        let at = |me: &Ticket, overrides: &QueueOverrides| {
            decide(me, &live, &settings(), &IDLE, overrides)
        };

        assert_eq!(
            (at(&high, &none), at(&low, &none)),
            (Gate::Start, Gate::Queue)
        );
        assert_eq!(
            (at(&high, &moved), at(&low, &moved)),
            (Gate::Queue, Gate::Start)
        );
    }

    #[test]
    fn a_ticket_without_a_rank_puts_everyone_in_time_order() {
        let low = ranked(item(1, 1, Kind::Waiting), Some(1));
        let high = ranked(item(2, 2, Kind::Waiting), Some(0));
        let old = ranked(item(3, 3, Kind::Waiting), None);
        let moved = QueueOverrides::from([(crate::ticket::file_name(&high), -1)]);
        let live = [low, high.clone(), old];

        assert_eq!(
            decide(&high, &live, &settings(), &IDLE, &moved),
            Gate::Queue
        );
    }

    #[test]
    fn the_caps_count_a_run_that_sorts_behind_the_waiting_ticket() {
        let running = ranked(item(1, 1, Kind::Running), Some(1));
        let waiting = ranked(item(2, 2, Kind::Waiting), Some(0));
        let live = [running, waiting.clone()];
        let one_at_a_time = Settings {
            max_parallel: Some(1),
            ..settings()
        };
        let loaded = Machine { load1: 5.5, ..IDLE };
        let none = QueueOverrides::new();

        assert_eq!(
            decide(&waiting, &live, &one_at_a_time, &IDLE, &none),
            Gate::Parallel
        );
        assert_eq!(
            decide(&waiting, &live, &settings(), &loaded, &none),
            Gate::Load
        );
    }

    #[test]
    fn the_first_ticket_starts_even_under_load() {
        let me = item(1, 1, Kind::Waiting);
        let busy = Machine {
            load1: 100.0,
            cores: 8.0,
            cpu_percent: Some(100.0),
            memory_available_bytes: None,
            now_ms: 0,
        };
        assert_eq!(
            gate(&me, std::slice::from_ref(&me), &settings(), &busy, 0),
            Gate::Start
        );
    }

    #[test]
    fn waits_behind_a_ticket_that_has_not_started() {
        let ahead = item(1, 1, Kind::Waiting);
        let me = item(2, 2, Kind::Waiting);
        assert_eq!(
            gate(&me, &[ahead, me.clone()], &settings(), &IDLE, 0),
            Gate::Queue
        );
    }

    #[test]
    fn max_parallel_counts_only_its_lane() {
        let text = Settings {
            max_parallel: Some(1),
            ..settings()
        };
        let running_heavy = item(1, 1, Kind::RunningHeavy);
        let light = item(2, 2, Kind::Waiting);
        let heavy = item(3, 3, Kind::WaitingHeavy);

        assert_eq!(
            gate(
                &light,
                &[running_heavy.clone(), light.clone()],
                &text,
                &IDLE,
                10_000_000
            ),
            Gate::Start
        );
        assert_eq!(
            gate(
                &heavy,
                &[running_heavy, heavy.clone()],
                &text,
                &IDLE,
                10_000_000
            ),
            Gate::Parallel
        );
    }

    #[test]
    fn light_runs_do_not_hold_a_heavy_head_so_lights_behind_it_wait_their_turn() {
        let one_each = Settings {
            max_parallel: Some(1),
            ..settings()
        };
        let running = item(1, 1, Kind::Running);
        let head = item(2, 2, Kind::WaitingHeavy);

        assert_eq!(
            gate(
                &head,
                &[running, head.clone()],
                &one_each,
                &IDLE,
                10_000_000
            ),
            Gate::Start
        );
    }

    #[test]
    fn a_light_ticket_skips_a_heavy_head_whose_lane_is_full() {
        let one_each = Settings {
            max_parallel: Some(1),
            ..settings()
        };
        let running = item(1, 1, Kind::RunningHeavy);
        let head = item(2, 2, Kind::WaitingHeavy);
        let light = item(3, 3, Kind::Waiting);

        assert_eq!(
            gate(
                &light,
                &[running, head, light.clone()],
                &one_each,
                &IDLE,
                10_000_000
            ),
            Gate::Start
        );
    }

    #[test]
    fn heavy_cap_holds_a_heavy_ticket() {
        let text = Settings {
            heavy_max_parallel: 1,
            ..settings()
        };
        let running = item(1, 1, Kind::RunningHeavy);
        let me = item(2, 2, Kind::WaitingHeavy);
        assert_eq!(
            gate(&me, &[running, me.clone()], &text, &IDLE, 10_000_000),
            Gate::Heavy
        );
    }

    #[test]
    fn load_and_cpu_hold_a_second_run() {
        let running = item(1, 1, Kind::Running);
        let me = item(2, 2, Kind::Waiting);
        let live = [running, me.clone()];
        let loaded = Machine { load1: 7.0, ..IDLE };
        let hot = Machine {
            cpu_percent: Some(95.0),
            ..IDLE
        };
        let unsampled = Machine {
            cpu_percent: None,
            ..IDLE
        };

        assert_eq!(
            gate(&me, &live, &settings(), &IDLE, 10_000_000),
            Gate::Start
        );
        assert_eq!(
            gate(&me, &live, &settings(), &loaded, 10_000_000),
            Gate::Load
        );
        assert_eq!(gate(&me, &live, &settings(), &hot, 10_000_000), Gate::Cpu);
        assert_eq!(
            gate(&me, &live, &settings(), &unsampled, 10_000_000),
            Gate::Cpu
        );
        assert_eq!(
            gate(
                &me,
                &live,
                &Settings {
                    max_cpu_percent: 101.0,
                    ..settings()
                },
                &unsampled,
                10_000_000
            ),
            Gate::Start
        );
    }

    #[rstest]
    #[case::heavy_below_the_floor(Kind::WaitingHeavy, Some(500), 1_499, Gate::Memory)]
    #[case::heavy_at_the_floor(Kind::WaitingHeavy, Some(500), 1_500, Gate::Start)]
    #[case::heavy_with_no_recorded_peak(Kind::WaitingHeavy, None, 0, Gate::Start)]
    #[case::light_below_the_floor(Kind::Waiting, Some(500), 0, Gate::Start)]
    fn the_memory_floor_holds_only_a_heavy_run_with_a_peak(
        #[case] kind: Kind,
        #[case] peak_bytes: Option<u64>,
        #[case] available: u64,
        #[case] want: Gate,
    ) {
        let text = memory_floor();
        let me = Ticket {
            peak_bytes,
            ..item(2, 2, kind)
        };
        let at = Machine {
            memory_available_bytes: Some(available),
            ..IDLE
        };
        let live = [item(1, 1, Kind::Running), me.clone()];

        assert_eq!(gate(&me, &live, &text, &at, 10_000_000), want);
        assert_eq!(
            gate(&me, std::slice::from_ref(&me), &text, &at, 10_000_000),
            Gate::Start,
            "an idle queue always starts one run"
        );
    }

    fn memory_floor() -> Settings {
        Settings {
            heavy_memory_floor_bytes: 1_000,
            ..settings()
        }
    }

    #[rstest]
    #[case::just_started(1_000, Gate::Memory)]
    #[case::settled(61_000, Gate::Start)]
    fn a_fresh_heavy_run_still_owes_its_peak(#[case] now: i64, #[case] want: Gate) {
        let running = Ticket {
            peak_bytes: Some(600),
            ..item(1, 1, Kind::RunningHeavy)
        };
        let me = Ticket {
            peak_bytes: Some(500),
            ..item(2, 2, Kind::WaitingHeavy)
        };
        let at = Machine {
            memory_available_bytes: Some(2_000),
            ..IDLE
        };

        assert_eq!(
            gate(&me, &[running, me.clone()], &memory_floor(), &at, now),
            want
        );
    }

    #[test]
    fn a_light_ticket_passes_a_heavy_one_held_for_memory() {
        let heavy = Ticket {
            peak_bytes: Some(500),
            ..item(2, 2, Kind::WaitingHeavy)
        };
        let light = item(3, 3, Kind::Waiting);
        let at = Machine {
            memory_available_bytes: Some(100),
            ..IDLE
        };
        let live = [item(1, 1, Kind::Running), heavy, light.clone()];

        assert_eq!(
            gate(&light, &live, &memory_floor(), &at, 10_000_000),
            Gate::Start
        );
    }

    #[test]
    fn a_fresh_run_counts_one_core_of_unsettled_load() {
        let fresh = Ticket {
            running_since_ms: Some(1_000),
            ..item(1, 1, Kind::Running)
        };
        let load = unsettled_load(&[&fresh], 1_000, 60_000);
        assert!(
            (load - 1.0).abs() < 1e-9,
            "a run that just started counts one core, got {load}"
        );
        let later = unsettled_load(&[&fresh], 61_000, 60_000);
        assert!(
            (later - (-1.0_f64).exp()).abs() < 1e-9,
            "one settle period later it counts 1/e, got {later}"
        );
    }

    #[test]
    fn skips_the_queue_only_after_three_quick_runs() {
        let text = settings();
        assert!(skips_queue(Some((4_999, 3)), &text));
        assert!(!skips_queue(Some((4_999, 2)), &text));
        assert!(!skips_queue(Some((5_000, 9)), &text));
        assert!(!skips_queue(None, &text));
    }

    #[rstest]
    #[case::quick((3, 900), 1, 5, 10_000, true)]
    #[case::too_few_runs((2, 900), 1, 5, 10_000, false)]
    #[case::one_slow_run((9, 60_000), 1, 5, 10_000, false)]
    #[case::turned_off((3, 900), 1, 0, 10_000, false)]
    #[case::one_over_the_cap_already((3, 900), 2, 5, 10_000, false)]
    #[case::peak_under_the_floor((3, 900), 1, 5, 1_400, false)]
    fn a_heavy_check_skips_the_queue(
        #[case] (runs, max_ms): (usize, u64),
        #[case] heavy_running: usize,
        #[case] heavy_seconds: u64,
        #[case] available: u64,
        #[case] skips: bool,
    ) {
        let settings = Settings {
            heavy_max_parallel: 1,
            heavy_skip_queue_seconds: heavy_seconds,
            heavy_memory_floor_bytes: 1_000,
            ..settings()
        };
        let me = Ticket {
            peak_bytes: Some(500),
            ..item(1, 1, Kind::WaitingHeavy)
        };
        let live: Vec<Ticket> = (2..)
            .take(heavy_running)
            .map(|pid| item(pid, 2, Kind::RunningHeavy))
            .collect();
        let machine = Machine {
            memory_available_bytes: Some(available),
            ..IDLE
        };
        let past = Some(Estimate {
            run_ms: 800,
            runs,
            max_ms,
        });

        assert_eq!(
            heavy_skips_queue(past, &me, &live, &settings, &machine),
            skips
        );
    }

    #[rstest]
    #[case::quick(5, 4_999, false)]
    #[case::slow(5, 5_000, true)]
    #[case::turned_off(0, 60_000, false)]
    fn a_slow_heavy_run_loses_the_skip(
        #[case] limit: u64,
        #[case] ran_ms: u64,
        #[case] lost: bool,
    ) {
        let cfg = Settings {
            heavy_skip_queue_seconds: limit,
            skip_queue_seconds: 10,
            ..settings()
        };

        assert_eq!(loses_heavy_skip(ran_ms, &cfg), lost);
    }

    #[test]
    fn a_heavy_check_without_history_queues() {
        assert!(!heavy_skips_queue(
            None,
            &item(1, 1, Kind::WaitingHeavy),
            &[],
            &settings(),
            &IDLE
        ));
    }
}
