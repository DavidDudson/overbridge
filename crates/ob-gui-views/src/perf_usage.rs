use ob_gui_api::{Resource, Token};
use ob_proto::gui::perf::{Perf, PerfLimit, PerfMarks, PerfUsage};

use crate::perf_fmt::duration;
use crate::perf_history::now;
use crate::table::{Cell, Column, Kind, Row, Value};

const fn resource(title: &'static str, of: Resource) -> Column {
    Column {
        title,
        kind: Kind::Resource(of),
    }
}

/// The GPU columns come last, shown only when a workspace's samples read one.
const COLUMNS: [Column; 13] = [
    Column {
        title: "Workspace",
        kind: Kind::Text,
    },
    resource("Mem now", Resource::Memory),
    resource("Mem avg", Resource::Memory),
    resource("Mem p95", Resource::Memory),
    resource("Mem max", Resource::Memory),
    resource("CPU now", Resource::Cpu),
    resource("CPU avg", Resource::Cpu),
    resource("CPU p95", Resource::Cpu),
    resource("CPU max", Resource::Cpu),
    resource("GPU now", Resource::Gpu),
    resource("GPU avg", Resource::Gpu),
    resource("GPU p95", Resource::Gpu),
    resource("GPU max", Resource::Gpu),
];
const WITHOUT_GPU: usize = 9;

pub(crate) fn columns(perf: Option<&Perf>) -> &'static [Column] {
    let gpu = perf.is_some_and(reads_gpu);
    COLUMNS
        .get(..if gpu { COLUMNS.len() } else { WITHOUT_GPU })
        .unwrap_or(&COLUMNS)
}

fn reads_gpu(perf: &Perf) -> bool {
    perf.usage.iter().any(|found| found.gpu.is_some())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LimitRow {
    pub label: &'static str,
    pub used_pct: Option<u64>,
    pub text: String,
    pub outlook: Option<String>,
}

pub(crate) fn rows(perf: &Perf) -> Vec<(Row, PerfMarks)> {
    perf.usage
        .iter()
        .map(|found| (row(found, reads_gpu(perf)), found.marks.clone()))
        .collect()
}

pub(crate) fn limits(perf: &Perf) -> Vec<LimitRow> {
    let Some(limits) = perf
        .limits
        .filter(|limits| limits.five_hour.is_some() || limits.weekly.is_some())
    else {
        return Vec::new();
    };

    vec![
        limit("5-hour limit", limits.five_hour, now(perf)),
        limit("7-day limit", limits.weekly, now(perf)),
    ]
}

fn outlook(found: PerfLimit, now: i64) -> Option<String> {
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "epoch milliseconds keep their whole part in f64"
    )]
    let left = found.resets_at?.get().mul_add(1000.0, -(now as f64));
    if left <= 0.0 {
        return None;
    }
    let reach = found
        .projected_pct
        .filter(|_| found.last_pct.get() < 100.0)
        .map_or_else(String::new, |pct| {
            let pct = pct.get();
            if pct > 100.0 {
                " At this rate you hit the limit before then.".to_owned()
            } else {
                format!(" At this rate you reach {:.0}% by then.", pct.round())
            }
        });

    Some(format!("Resets in {}.{reach}", duration(left)))
}

fn limit(label: &'static str, found: Option<PerfLimit>, now: i64) -> LimitRow {
    let Some(found) = found else {
        return LimitRow {
            label,
            used_pct: None,
            text: "No samples".to_owned(),
            outlook: None,
        };
    };
    let burn = found
        .burn_per_hour
        .map_or_else(String::new, |burn| format!(" · {:.1}%/h", burn.get()));

    LimitRow {
        label,
        used_pct: Some(rounded(found.last_pct.get())),
        text: format!(
            "{:.0}% used · peak {:.0}%{burn}",
            found.last_pct.get().round(),
            found.pct.max.get().round()
        ),
        outlook: outlook(found, now),
    }
}

fn row(found: &PerfUsage, gpu: bool) -> Row {
    let shown: String = found.ws.chars().filter(|ch| !ch.is_control()).collect();
    let name = Cell {
        value: Some(Value::Text(shown.clone())),
        text: shown,
        token: Token::Ink,
        hover: None,
    };
    let (mem, cpu) = (found.mem_kb, found.cpu);
    let memory =
        [found.last_mem_kb, mem.avg, mem.p95, mem.max].map(|kb| figure(kb.get(), size(kb.get())));
    let processor = [found.last_cpu, cpu.avg, cpu.p95, cpu.max]
        .map(|share| figure(share.get(), percent(share.get())));
    let graphics = gpu.then(|| {
        let stat = found.gpu;
        [
            found.last_gpu,
            stat.map(|gpu| gpu.avg),
            stat.map(|gpu| gpu.p95),
            stat.map(|gpu| gpu.max),
        ]
        .map(|share| {
            share.map_or_else(
                || Cell {
                    value: None,
                    text: String::new(),
                    token: Token::InkMuted,
                    hover: None,
                },
                |share| figure(share.get(), percent(share.get())),
            )
        })
    });

    Row {
        id: found.ws.clone(),
        cells: std::iter::once(name)
            .chain(memory)
            .chain(processor)
            .chain(graphics.into_iter().flatten())
            .collect(),
    }
}

fn figure(sorted_by: f64, text: String) -> Cell {
    Cell {
        value: Some(Value::Number(rounded(sorted_by * 10.0))),
        text,
        token: Token::InkMuted,
        hover: None,
    }
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a float cast saturates, and every figure here is a small non-negative amount"
)]
const fn rounded(value: f64) -> u64 {
    value.round() as u64
}

pub(crate) fn size(kb: f64) -> String {
    if kb >= 1_048_576.0 {
        format!("{:.1}G", kb / 1_048_576.0)
    } else if kb >= 1024.0 {
        format!("{:.0}M", (kb / 1024.0).round())
    } else {
        format!("{:.0}K", kb.round())
    }
}

fn percent(share: f64) -> String {
    if share >= 10.0 {
        format!("{:.0}%", share.round())
    } else {
        format!("{share:.1}%")
    }
}

#[cfg(test)]
mod tests {
    use ob_proto::gui::Figure;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    const PERF: &str = include_str!("../../../proto/fixtures/gui/gui-perf.full.json");

    fn perf() -> Perf {
        serde_json::from_str(PERF).unwrap()
    }

    #[test]
    fn a_workspace_row_reads_memory_then_cpu() {
        let first: Vec<String> = rows(&perf())[0]
            .0
            .cells
            .iter()
            .map(|cell| cell.text.clone())
            .collect();

        assert_eq!(
            first,
            [
                "heavy", "900K", "10K", "20K", "30K", "1.5%", "1.0%", "2.0%", "3.0%"
            ]
        );
    }

    #[test]
    fn names_that_differ_only_by_control_bytes_keep_their_own_row() {
        let mut perf = perf();
        perf.usage[0].ws = "a\u{1}".to_owned();
        perf.usage[1].ws = "a".to_owned();

        let ids: Vec<String> = rows(&perf)
            .into_iter()
            .map(|(row, _)| row)
            .collect::<Vec<_>>()
            .into_iter()
            .map(|row| row.id)
            .collect();

        assert_eq!(ids, ["a\u{1}", "a"]);
    }

    #[test]
    fn each_limit_reads_used_peak_and_burn_and_says_when_it_has_no_samples() {
        let shown: Vec<(&str, Option<u64>, String)> = limits(&perf())
            .into_iter()
            .map(|row| (row.label, row.used_pct, row.text))
            .collect();

        assert_eq!(
            shown,
            [
                (
                    "5-hour limit",
                    Some(48),
                    "48% used · peak 100% · 16.0%/h".to_owned()
                ),
                ("7-day limit", None, "No samples".to_owned()),
            ]
        );
    }

    #[rstest]
    #[case::on_track(
        48.0,
        80.0,
        7800,
        Some("Resets in 2h10m. At this rate you reach 80% by then.")
    )]
    #[case::runs_out(
        48.0,
        130.0,
        7800,
        Some("Resets in 2h10m. At this rate you hit the limit before then.")
    )]
    #[case::just_short(
        48.0,
        99.6,
        7800,
        Some("Resets in 2h10m. At this rate you reach 100% by then.")
    )]
    #[case::already_full(100.0, 130.0, 7800, Some("Resets in 2h10m."))]
    #[case::closed(48.0, 80.0, -1, None)]
    fn a_limit_says_when_it_resets_and_where_this_rate_puts_it(
        #[case] used: f64,
        #[case] projected: f64,
        #[case] left_secs: i32,
        #[case] want: Option<&str>,
    ) {
        let mut perf = perf();
        perf.at = Some(Figure::from(1_000_000.0));
        let limit = perf.limits.as_mut().unwrap().five_hour.as_mut().unwrap();
        limit.last_pct = Figure::from(used);
        limit.projected_pct = Some(Figure::from(projected));
        limit.resets_at = Some(Figure::from(f64::from(left_secs) + 1000.0));

        assert_eq!(limits(&perf)[0].outlook.as_deref(), want);
    }

    #[test]
    fn no_limit_samples_at_all_shows_no_limits() {
        let mut perf = perf();
        perf.limits = None;

        assert_eq!(limits(&perf), []);
    }

    #[rstest]
    #[case(512.0, "512K")]
    #[case(1024.0, "1M")]
    #[case(1_572_864.0, "1.5G")]
    fn memory_takes_the_unit_that_fits(#[case] kb: f64, #[case] text: &str) {
        assert_eq!(size(kb), text);
    }

    #[rstest]
    #[case(9.96, "10.0%")]
    #[case(10.5, "11%")]
    #[case(250.0, "250%")]
    fn cpu_drops_its_decimal_from_ten_percent(#[case] share: f64, #[case] text: &str) {
        assert_eq!(percent(share), text);
    }
}
