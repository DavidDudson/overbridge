//! Draws the header's usage chips and the popover under them.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Entity, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Pixels, RenderOnce, StatefulInteractiveElement as _, Styled as _, Window,
    deferred, div, px, rgb,
};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::control_ids::AGENT_USAGE;
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{Theme, Token};
use ob_gui_views::{Heat, UsageChip, UsageDetail, UsageGraph};

use crate::chart::Chart;
use crate::click_log;
use crate::controls::clickable::Clickable as _;
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;
use crate::overlays::surface;
use crate::resource_icon::{resource_icon, resource_label};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UsageInput {
    OverChips(bool),
    OverPanel(bool),
    /// A press on the chips pins the popover, or unpins it.
    Press,
    /// A press outside the popover.
    Away,
}

pub(crate) type OnUsage = Rc<dyn Fn(UsageInput, &mut Window, &mut App)>;

const fn token(heat: Heat) -> Token {
    match heat {
        Heat::Normal => Token::InkMuted,
        Heat::Attention => Token::StatusAttention,
        Heat::High => Token::StatusFailed,
    }
}

fn chip(found: &UsageChip, theme: &Theme) -> AnyElement {
    let ink = rgb(theme.color(token(found.heat)).hex());

    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(space::S4)))
        .typeset(text::LABEL)
        .text_color(ink)
        // a resource keeps its own colour; the figure carries the load level
        .child(found.measure.resource().map_or_else(
            || {
                Icon::new(Lucide::Layers)
                    .with_size(px(f32::from(size::ICON)))
                    .text_color(ink)
            },
            |resource| resource_icon(resource, theme),
        ))
        .child(found.text.clone())
        .into_any_element()
}

fn graph(at: usize, found: &UsageGraph, theme: &Theme) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let ink = paint(match found.heat {
        Heat::Normal => Token::Ink,
        heat @ (Heat::Attention | Heat::High) => token(heat),
    });

    div()
        .flex()
        .flex_col()
        .gap(px(f32::from(space::S2)))
        .child(
            div()
                .flex()
                .justify_between()
                .child(
                    resource_label(found.measure.resource(), found.measure.label(), theme)
                        .text_color(paint(Token::InkBright)),
                )
                .child(div().text_color(ink).child(found.text.clone())),
        )
        .child(
            div()
                .h(px(f32::from(size::USAGE_GRAPH)))
                .child(Chart::new(at, found.graph.clone(), theme)),
        )
        .into_any_element()
}

fn panel(
    detail: &UsageDetail,
    theme: &Theme,
    on_usage: &OnUsage,
    chips: Entity<Bounds<Pixels>>,
    room: f32,
) -> AnyElement {
    let muted = rgb(theme.color(Token::InkMuted).hex());
    let over = Rc::clone(on_usage);
    let away = Rc::clone(on_usage);
    let processes = detail.processes.iter().map(|line| {
        div()
            .flex()
            .gap(px(f32::from(space::S8)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .pl(px(f32::from(space::S12) * f32::from(line.depth)))
                    .child(line.label.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(muted)
                    .child(line.figures.clone()),
            )
    });
    let more = (detail.more > 0).then(|| {
        div()
            .text_color(muted)
            .child(format!("+{} more", detail.more))
    });
    let subagents = (!detail.subagents.is_empty()).then(|| {
        div()
            .flex()
            .flex_col()
            .child(div().text_color(muted).child("Subagents"))
            .children(
                detail
                    .subagents
                    .iter()
                    .map(|kind| div().child(kind.clone())),
            )
    });

    surface(div(), theme, radius::POPUP)
        .id("agent-usage")
        .occlude()
        .w(px(f32::from(size::USAGE_PANEL)))
        .max_h(px(room))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(f32::from(space::S8)))
        .p(px(f32::from(space::S12)))
        .typeset(text::LABEL)
        .text_color(rgb(theme.color(Token::Ink).hex()))
        .on_hover(move |entered, window, cx| over(UsageInput::OverPanel(*entered), window, cx))
        .on_mouse_down_out(move |event, window, cx| {
            // a press on the chips is `Press`'s
            if !chips.read(cx).contains(&event.position) {
                away(UsageInput::Away, window, cx);
            }
        })
        .children(
            detail
                .graphs
                .iter()
                .enumerate()
                .map(|(at, found)| graph(at, found, theme)),
        )
        .child(div().flex().flex_col().children(processes).children(more))
        .children(subagents)
        .into_any_element()
}

/// The chips, and the popover hung under them while it is open.
#[derive(IntoElement)]
pub(crate) struct UsageChips {
    chips: Vec<UsageChip>,
    detail: Option<UsageDetail>,
    theme: Theme,
    on_usage: OnUsage,
}

impl UsageChips {
    pub(crate) const fn new(
        chips: Vec<UsageChip>,
        detail: Option<UsageDetail>,
        theme: Theme,
        on_usage: OnUsage,
    ) -> Self {
        Self {
            chips,
            detail,
            theme,
            on_usage,
        }
    }
}

impl RenderOnce for UsageChips {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            chips,
            detail,
            theme,
            on_usage,
        } = self;
        let bounds = window.use_keyed_state("agent-usage-bounds", cx, |_, _| Bounds::default());
        let chips_bottom = bounds.read(cx).bottom();
        // the popover scrolls in what is left of the window under the header
        let room = f32::from(window.viewport_size().height)
            - f32::from(chips_bottom)
            - f32::from(space::S8);
        let over = Rc::clone(&on_usage);
        let press = Rc::clone(&on_usage);
        let open = detail.map(|detail| {
            div().absolute().top_full().right_0().child(deferred(panel(
                &detail,
                &theme,
                &on_usage,
                bounds.clone(),
                room,
            )))
        });

        div()
            .relative()
            .flex_none()
            .self_stretch()
            .flex()
            .on_children_prepainted(move |children, _, cx| {
                if let Some(chips) = children.first() {
                    bounds.update(cx, |bounds, _| *bounds = *chips);
                }
            })
            .child(
                div()
                    .id("agent-usage-chips")
                    .debug_selector(|| "agent-usage-chips".to_owned())
                    .flex()
                    .items_center()
                    .gap(px(f32::from(space::S6)))
                    .clickable(&theme)
                    .on_hover(move |entered, window, cx| {
                        over(UsageInput::OverChips(*entered), window, cx);
                    })
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        click_log::record(AGENT_USAGE, window, cx);
                        press(UsageInput::Press, window, cx);
                    })
                    .children(chips.iter().map(|found| chip(found, &theme))),
            )
            .children(open)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui::{Context, Modifiers, Render, TestAppContext, point};
    use ob_gui_views::{Graph, Marks, Measure};
    use pretty_assertions::assert_eq;

    use super::*;

    struct Header(OnUsage);

    impl Render for Header {
        fn render(&mut self, _: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
            let chip = UsageChip {
                measure: Measure::Cpu,
                text: "15%".to_owned(),
                heat: Heat::Normal,
            };

            let detail = UsageDetail {
                graphs: [Measure::Cpu, Measure::Memory]
                    .map(|measure| UsageGraph {
                        measure,
                        text: "0".to_owned(),
                        heat: Heat::Normal,
                        graph: Graph {
                            name: "usage".into(),
                            resource: None,
                            latest: "0".to_owned(),
                            summary: String::new(),
                            levels: Vec::new(),
                            ticks: Vec::new(),
                            buckets: Vec::new(),
                            marks: Marks::Lines,
                            series: Vec::new(),
                        },
                    })
                    .to_vec(),
                processes: Vec::new(),
                more: 0,
                subagents: Vec::new(),
            };

            div().flex().h(px(24.0)).child(UsageChips::new(
                vec![chip],
                Some(detail),
                Theme::darcula(),
                Rc::clone(&self.0),
            ))
        }
    }

    #[gpui::test]
    fn the_pointer_over_the_chips_and_a_press_are_reported(cx: &mut TestAppContext) {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let into = Rc::clone(&seen);
        let on_usage: OnUsage = Rc::new(move |input, _, _| into.borrow_mut().push(input));
        let (_, cx) = cx.add_window_view(|_, _| Header(on_usage));
        cx.run_until_parked();
        let chips = cx.debug_bounds("agent-usage-chips").expect("drawn chips");

        cx.simulate_mouse_move(chips.center(), None, Modifiers::none());
        cx.simulate_click(chips.center(), Modifiers::none());
        cx.simulate_mouse_move(point(px(600.0), px(600.0)), None, Modifiers::none());

        assert_eq!(
            *seen.borrow(),
            [
                UsageInput::OverChips(true),
                UsageInput::Press,
                UsageInput::OverChips(false)
            ]
        );
    }
}
