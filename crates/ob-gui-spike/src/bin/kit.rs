//! Spike #1063: gpui-component with a Darcula theme. Flex worklist with Tag chips, and its virtualized Diff widget.
//! Env: OB_PANE=diff|list, OB_DIFF_RANGE=<git range>, OB_GUI_EXIT=1 quits after the first frame, OB_GUI_ROWS=n.
use std::rc::Rc;
use std::time::Instant;

use gpui::{App, Bounds, Context, Entity, IntoElement, ParentElement, Render, Styled, Window, WindowBounds, WindowOptions, div, prelude::*, px, size, uniform_list};
use gpui_component::diff::{Diff, DiffFile, DiffMode, DiffState};
use gpui_component::tag::Tag;
use gpui_component::{ActiveTheme as _, Root, Theme, ThemeSet, h_flex, v_flex};
use ob_proto::gui::WorkRow;

const DARCULA: &str = include_str!("../../themes/darcula.json");

struct Kit {
    rows: Vec<WorkRow>,
    diff: Option<Entity<DiffState>>,
    started: Instant,
    reported: bool,
}

fn chip(status: &str) -> Tag {
    match status.len() % 4 {
        0 => Tag::primary(),
        1 => Tag::success(),
        2 => Tag::warning(),
        _ => Tag::info(),
    }
}

impl Render for Kit {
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
        let body = if let Some(diff) = &self.diff {
            Diff::new(diff).into_any_element()
        } else {
            let count = self.rows.len();
            uniform_list(
                "worklist",
                count,
                cx.processor(|this, range: std::ops::Range<usize>, _window, cx| {
                    range
                        .filter_map(|ix| this.rows.get(ix).map(|row| (ix, row)))
                        .map(|(ix, row)| {
                            let status = format!("{:?}", row.status);
                            h_flex()
                                .id(ix)
                                .h(px(28.0))
                                .px_3()
                                .gap_2()
                                .items_center()
                                .hover(|s| s.bg(cx.theme().list_hover))
                                .child(div().w(px(120.0)).text_color(cx.theme().muted_foreground).child(format!("{}#{}", row.repo, row.id)))
                                .child(chip(&status).child(status.clone()))
                                .child(div().flex_1().overflow_hidden().whitespace_nowrap().child(row.title.clone()))
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .size_full()
            .into_any_element()
        };
        v_flex().size_full().bg(cx.theme().background).text_color(cx.theme().foreground).child(body)
    }
}

fn model(rows: usize) -> Vec<WorkRow> {
    let fixture = include_str!("../../../../proto/fixtures/gui-input/gui-worklist.full.json");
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
    let started = Instant::now();
    let count: usize = std::env::var("OB_GUI_ROWS").ok().and_then(|raw| raw.parse().ok()).unwrap_or(200);
    let rows = model(count);
    let diff_mode = std::env::var("OB_PANE").is_ok_and(|p| p == "diff");
    gpui_platform::application().run(move |cx: &mut App| {
        gpui_component::init(cx);
        if let Ok(set) = serde_json::from_str::<ThemeSet>(DARCULA) {
            for config in set.themes {
                Theme::global_mut(cx).apply_config(&Rc::new(config));
            }
        }
        let bounds = Bounds::centered(None, size(px(1280.0), px(760.0)), cx);
        let opened = cx.open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
            move |window, cx| {
                let diff = diff_mode.then(|| {
                    let range = std::env::var("OB_DIFF_RANGE").unwrap_or_else(|_| "HEAD~3".to_owned());
                    let patch = std::process::Command::new("git")
                        .args(["diff", "-U3", &range, "--", "crates", "src"])
                        .output()
                        .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
                        .unwrap_or_default();
                    let parse = Instant::now();
                    let files = DiffFile::parse(&patch).unwrap_or_default();
                    eprintln!("diff_files={} parse_ms={:.1}", files.len(), parse.elapsed().as_secs_f64() * 1000.0);
                    cx.new(|cx| DiffState::new(files, cx).with_mode(DiffMode::Split))
                });
                let view = cx.new(|_| Kit { rows, diff, started, reported: false });
                cx.new(|cx| Root::new(view, window, cx))
            },
        );
        opened.detach_and_log_err(cx);
        cx.activate(true);
    });
}
