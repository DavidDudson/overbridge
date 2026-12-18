//! Throwaway iced spike: the #590 worklist window. A plain `scrollable` column, the idiomatic iced list.
//! Env: OB_GUI_EXIT=1 quits after the first presented frame; OB_GUI_ROWS=n sets the row count (default 200).

use std::time::Instant;

use iced::widget::{column, container, scrollable, text};
use iced::{Background, Color, Element, Length, Subscription, Task, Theme, window};
use ob_proto::gui::WorkRow;

struct List {
    rows: Vec<WorkRow>,
    started: Instant,
    frames: u32,
}

#[derive(Debug, Clone)]
enum Msg {
    Frame,
}

fn update(state: &mut List, msg: Msg) -> Task<Msg> {
    let Msg::Frame = msg;
    state.frames += 1;
    // Frame 1 is the redraw request that draws the first frame; frame 2 starts after it was presented,
    // which is what GPUI's `on_next_frame` after the first render measures.
    if state.frames == 2 {
        eprintln!("first_frame_ms={:.1}", state.started.elapsed().as_secs_f64() * 1000.0);
        if std::env::var_os("OB_GUI_EXIT").is_some() {
            return iced::exit();
        }
    }
    Task::none()
}

fn subscription(state: &List) -> Subscription<Msg> {
    if state.frames < 2 { window::frames().map(|_| Msg::Frame) } else { Subscription::none() }
}

fn view(state: &List) -> Element<'_, Msg> {
    let rows = state.rows.iter().map(|row| {
        container(text(format!("{}#{} [{:?}] {}", row.repo, row.id, row.status, row.title)))
            .height(24)
            .padding([0, 8])
            .into()
    });
    container(scrollable(column(rows)).width(Length::Fill).height(Length::Fill))
        .width(Length::Fill)
        .height(Length::Fill)
        .style(|_| container::Style {
            background: Some(Background::Color(Color::from_rgb8(0x1e, 0x1e, 0x2e))),
            text_color: Some(Color::from_rgb8(0xcd, 0xd6, 0xf4)),
            ..container::Style::default()
        })
        .into()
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

fn main() -> iced::Result {
    let started = Instant::now();
    let count: usize = std::env::var("OB_GUI_ROWS").ok().and_then(|raw| raw.parse().ok()).unwrap_or(200);
    iced::application(
        move || {
            let rows = model(count);
            eprintln!("model_ready_ms={:.1} rows={}", started.elapsed().as_secs_f64() * 1000.0, rows.len());
            List { rows, started, frames: 0 }
        },
        update,
        view,
    )
    .subscription(subscription)
    .theme(|_: &List| Theme::Dark)
    .window_size((900.0, 600.0))
    .centered()
    .run()
}
