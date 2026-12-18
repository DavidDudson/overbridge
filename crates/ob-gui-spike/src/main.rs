//! Throwaway GPUI spike: a virtualized list fed by the ob-view worklist model.
//! Env: OB_GUI_BENCH=1 logs timings to stderr; OB_GUI_EXIT=1 quits after the first presented frame;
//! OB_GUI_ROWS=n sets the row count (default 200).

use std::time::Instant;

use gpui::{
    App, Application, Bounds, Context, Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb, size,
    uniform_list,
};
use ob_proto::gui::WorkRow;

struct List {
    rows: Vec<WorkRow>,
    started: Instant,
    reported: bool,
}

impl Render for List {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.reported {
            self.reported = true;
            let started = self.started;
            let exit = std::env::var_os("OB_GUI_EXIT").is_some();
            window.on_next_frame(move |_, cx| {
                eprintln!("first_frame_ms={:.1}", started.elapsed().as_secs_f64() * 1000.0);
                if exit {
                    cx.quit();
                }
            });
        }
        let count = self.rows.len();
        div()
            .size_full()
            .bg(rgb(0x1e1e2e))
            .text_color(rgb(0xcdd6f4))
            .child(uniform_list(
                "worklist",
                count,
                cx.processor(|this, range: std::ops::Range<usize>, _window, _cx| {
                    range
                        .filter_map(|ix| this.rows.get(ix).map(|row| (ix, row)))
                        .map(|(ix, row)| {
                            div()
                                .id(ix)
                                .h(px(24.0))
                                .px_2()
                                .child(format!("{}#{} [{:?}] {}", row.repo, row.id, row.status, row.title))
                        })
                        .collect::<Vec<_>>()
                }),
            ).size_full())
    }
}

fn model(rows: usize) -> Vec<WorkRow> {
    let fixture = include_str!("../../../proto/fixtures/gui-input/gui-worklist.full.json");
    let mut value: serde_json::Value = serde_json::from_str(fixture).unwrap_or_default();
    let base = value["cache"]["rows"].as_array().cloned().unwrap_or_default();
    let mut out = Vec::new();
    for ix in 0..rows {
        let mut row = base[ix % base.len()].clone();
        row["id"] = serde_json::json!(ix.to_string());
        row["title"] = serde_json::json!(format!("work item number {ix} with a realistic length title"));
        out.push(row);
    }
    value["cache"]["rows"] = serde_json::Value::Array(out);
    let input: ob_view::worklist::Input = serde_json::from_value(value).unwrap_or_else(|_| std::process::exit(2));
    ob_view::worklist::worklist(input).rows
}

fn main() {
    env_logger::init();
    let started = Instant::now();
    let rows: usize = std::env::var("OB_GUI_ROWS").ok().and_then(|raw| raw.parse().ok()).unwrap_or(200);
    let list = model(rows);
    eprintln!("model_ready_ms={:.1} rows={}", started.elapsed().as_secs_f64() * 1000.0, list.len());
    gpui_platform::application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(900.0), px(600.0)), cx);
        let opened = cx.open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
            move |_, cx| cx.new(|_| List { rows: list, started, reported: false }),
        );
        opened.detach_and_log_err(cx);
        cx.activate(true);
    });
}
