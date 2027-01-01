//! The shown workspace's proposals as a side of the split, and on the orchestrator's screen those no workspace owns.
//! The change is drawn by the diff pane.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Window, canvas, div,
    px, relative,
};
use ob_gui_api::metrics::size;
use ob_gui_api::{Key, KeyOutcome, Modifiers, Pane as _, Size, Theme};
use ob_gui_diff::{CodeRef, Side};
use ob_gui_diff_gpui::{Command, DiffConfig, DiffPane, HunkId, Mode, OnPick, Pick};
use ob_gui_views::{DiffPlace, ProposalShown, ProposalSubject, RequestScope, ViewLine};

use super::{
    Cover, Overlay, Shell, content_host, header_row, layout_switch, panel_host, pending_side,
    requests_side,
};
use crate::controls::view_header::{Control, ViewHeader};
use crate::diff_column::Width;
use crate::overlays::context_menu::{Entry, Item};
use crate::proposals_files::{self, ProposalFiles};
use crate::proposals_host::{Done, Job};
use crate::sides::Content;
use crate::tabs::Tab;
use crate::{diffs, lines_view, requests_view};

/// What the last render did with the pane.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Frame {
    #[default]
    Absent,
    Covered,
    Clear,
}

/// The change as the diff pane draws it.
struct Change {
    subject: ProposalSubject,
    text: String,
    /// The pane's line numbers are the proposal's.
    numbered: bool,
    needed: BTreeSet<(HunkId, usize)>,
    seen: BTreeSet<(HunkId, usize)>,
    pane: RefCell<DiffPane>,
}

impl Change {
    fn new(shown: &ProposalShown<'_>, theme: Theme) -> Self {
        let ProposalFiles { files, numbered } = proposals_files::files(shown.file, shown.text);
        let config = diffs::pane_config();
        let config = if shown.prose {
            DiffConfig {
                syntax_max_bytes: 0,
                ..config
            }
        } else {
            config
        };
        let needed = proposals_files::needed(&files, numbered && shown.whole);
        let mut pane = DiffPane::new(Vec::new(), theme, config).read_only();
        pane.set_files(files, Vec::new());

        Self {
            subject: shown.subject.clone(),
            text: shown.text.to_owned(),
            numbered,
            needed,
            seen: BTreeSet::new(),
            pane: RefCell::new(pane),
        }
    }

    fn holds(&self, shown: &ProposalShown<'_>) -> bool {
        self.subject == shown.subject && self.text == shown.text
    }

    fn read(&self) -> bool {
        !self.needed.is_empty() && self.needed.is_subset(&self.seen)
    }
}

#[derive(Default)]
pub(super) struct ProposalsSide {
    /// The pane's side has the keyboard.
    keys: bool,
    /// Shown on the orchestrator's screen, in its terminal's place.
    root: bool,
    /// What the pane covered on its side, to put back when it closes.
    pub(super) replaced: Option<Content>,
    change: Option<Change>,
    /// The line the diff pane was last put on.
    at: Option<DiffPlace>,
    frame: Cell<Frame>,
    /// The room of the change, as last laid out.
    size: Rc<Cell<Option<(f32, f32)>>>,
    foot_scroll: ScrollHandle,
    /// The foot lines last drawn; new ones scroll into view.
    foot_lines: Vec<ViewLine>,
}

/// Counts the lines the last render drew with nothing over them.
fn take_read(shell: &mut Shell) {
    if shell.changes.frame.get() != Frame::Clear {
        return;
    }
    let Some(change) = shell.changes.change.as_mut() else {
        return;
    };
    change.seen.extend(change.pane.borrow().read_lines());
    let read = change.read()
        && shell
            .proposals
            .shown()
            .is_some_and(|shown| change.holds(&shown));
    if read {
        shell.proposals.mark_read();
    }
}

/// Whether this render draws the pane.
fn wanted(shell: &Shell) -> bool {
    on_root(shell)
        || shell
            .controller
            .workspaces()
            .focused()
            .is_some_and(|ws| content_host::on_screen(shell, ws, Content::Proposals).is_some())
}

/// Once a render, before anything is drawn.
pub(super) fn sync(shell: &mut Shell, cx: &Context<'_, Shell>) {
    take_read(shell);
    shell.changes.frame.set(Frame::Absent);
    shell.proposals.show(requests_side::scope(shell));
    if !wanted(shell) {
        return;
    }
    load(shell);
    fit(shell, cx);
    reveal(shell);
    let said = shell.proposals.foot();
    if shell.changes.foot_lines != said {
        shell.changes.foot_scroll.scroll_to_bottom();
        shell.changes.foot_lines = said;
    }
}

fn load(shell: &mut Shell) {
    let shown = shell.proposals.shown();
    let held = match (&shown, &shell.changes.change) {
        (Some(shown), Some(change)) => change.holds(shown),
        (None, None) => true,
        (Some(_), None) | (None, Some(_)) => false,
    };
    if !held {
        shell.changes.change = shown.map(|shown| Change::new(&shown, shell.launched.theme.clone()));
        shell.changes.at = None;
    }
}

/// Beside another side the pane is too narrow for two columns.
fn narrow(shell: &Shell) -> bool {
    !on_root(shell)
        && shell.diff.column.width() == Width::Wide
        && shell.diff.column.enlarged.is_none()
}

fn fit(shell: &mut Shell, cx: &Context<'_, Shell>) {
    let (narrow, picked) = (narrow(shell), shell.picked_layout());
    let shared = shell.diff.header.prefs;
    let measured = shell.changes.size.get();
    let Some(change) = shell.changes.change.as_mut() else {
        return;
    };
    let pane = change.pane.get_mut();
    let chosen = pane.sync_prefs(shared);
    pane.fit_mode(narrow, picked);
    if let Some((width, height)) = measured {
        pane.resized(Size {
            width: u32::from(px(width)),
            height: u32::from(px(height)),
        });
    }
    if let Some(chosen) = chosen {
        shell.diff.header.prefs = chosen;
        shell.save_layout(cx);
    }
}

/// Puts the diff pane on the line the proposals moved to.
fn reveal(shell: &mut Shell) {
    let place = shell.proposals.place();
    if place == shell.changes.at {
        return;
    }
    shell.changes.at = place;
    let Some((change, place)) = shell.changes.change.as_mut().zip(place) else {
        return;
    };
    if !change.numbered {
        return;
    }
    let pane = change.pane.get_mut();
    let Some(path) = pane.state().files().first().map(|file| file.path.clone()) else {
        return;
    };
    pane.show_code(&CodeRef {
        repo: String::new(),
        pr: None,
        path,
        old: place.old,
        lines: Some(place.no..=place.no),
    });
}

/// Whether the orchestrator's screen shows the pane.
pub(super) fn on_root(shell: &Shell) -> bool {
    shell.changes.root && shell.layers.overlay == Overlay::Tab(Tab::Orchestrator)
}

pub(super) fn focused(shell: &Shell) -> bool {
    on_root(shell)
        || shell.changes.keys
            && !shell.tops.focused
            && shell.controller.workspaces().focused().is_some_and(|ws| {
                content_host::on_screen(shell, ws, Content::Proposals).is_some()
                    && !pending_side::diff_has_keys(shell, ws)
            })
}

/// Every other taker of the keyboard goes through `Shell::focus_turns`, which calls this.
pub(super) const fn release(shell: &mut Shell) {
    shell.changes.keys = false;
}

pub(super) fn take_keys(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    shell.focus_top(false);
    shell.focus_turns(false);
    shell.diff.column.blur();
    shell.changes.keys = true;
    window.focus(&shell.window.focus, cx);
}

/// The pane has just come up: it takes the keyboard and reads the list again.
pub(super) fn opened(shell: &mut Shell, cx: &Context<'_, Shell>) {
    shell.changes.keys = true;
    raised(shell);
    let job = shell.proposals.reader();
    cx.spawn(async move |this, cx| {
        let done = cx
            .background_executor()
            .spawn(async move { job.run() })
            .await;
        this.update(cx, |shell, cx| {
            shell.proposals.finish(done);
            cx.notify();
        })
        .unwrap_or_default();
    })
    .detach();
}

/// Starts on the first proposal that waits, with none of its lines read.
pub(super) fn raised(shell: &mut Shell) {
    shell.changes.change = None;
    shell.proposals.reland();
}

/// The chord, the palette and the header's count: brings the pane up, gives it the keyboard, or closes it.
pub(super) fn press(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    if shell.layers.overlay == Overlay::Tab(Tab::Orchestrator) {
        show_on_root(shell, !shell.changes.root, window, cx);
        return;
    }
    let Some(ws) = shell.controller.workspaces().focused().map(str::to_owned) else {
        shell.toggle_tab(Tab::Orchestrator, window, cx);
        show_on_root(shell, true, window, cx);
        return;
    };
    if content_host::on_screen(shell, &ws, Content::Proposals).is_some() && !focused(shell) {
        take_keys(shell, window, cx);
    } else {
        content_host::toggle(shell, Content::Proposals, cx);
        if content_host::on_screen(shell, &ws, Content::Proposals).is_some() {
            take_keys(shell, window, cx);
        }
    }
}

/// The palette's entry: brings the pane up with the keyboard, and never closes it.
pub(super) fn show(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    shell.layers.cover = Cover::None;
    shell.diff.column.enlarged = None;
    if !focused(shell) {
        press(shell, window, cx);
    }
}

fn show_on_root(shell: &mut Shell, show: bool, window: &mut Window, cx: &mut Context<'_, Shell>) {
    shell.changes.root = show;
    if show {
        requests_side::leave_root(shell);
        opened(shell, cx);
        window.focus(&shell.window.focus, cx);
    } else {
        shell.focus_overlay(window, cx);
    }
}

/// Opening the orchestrator's screen starts on its terminal.
pub(super) const fn leave_root(shell: &mut Shell) {
    shell.changes.root = false;
}

/// The diff pane lists its files over the change.
fn listing(shell: &Shell) -> bool {
    shell
        .changes
        .change
        .as_ref()
        .is_some_and(|change| change.pane.borrow().listing().is_some())
}

pub(super) fn wants_escape(shell: &Shell) -> bool {
    focused(shell) && (shell.proposals.wants_escape() || listing(shell))
}

/// How many of `ws`'s proposals wait.
pub(super) fn waiting_in(shell: &Shell, ws: &str) -> usize {
    shell
        .proposals
        .waiting(&RequestScope::Workspace(ws.to_owned()))
}

/// The heading, notes and questions under the change while the last render drew the pane.
pub(super) fn drawn(shell: &Shell) -> Option<Vec<ViewLine>> {
    (shell.changes.frame.get() != Frame::Absent)
        .then(|| [shell.proposals.head(), shell.proposals.foot()].concat())
}

pub(super) fn set_theme(shell: &mut Shell, theme: &Theme) {
    if let Some(change) = shell.changes.change.as_mut() {
        change.pane.get_mut().set_theme(theme.clone());
    }
}

/// A key or button that may decide: what is listed and what was on screen are settled first.
fn settle(shell: &mut Shell) {
    take_read(shell);
    shell.proposals.show(requests_side::scope(shell));
    let shown = shell.proposals.shown();
    let held = shown.is_some_and(|shown| {
        let change = shell.changes.change.as_ref();
        change.is_some_and(|change| change.holds(&shown))
    });
    let clear = shell.changes.frame.get() == Frame::Clear
        && requests_side::uncovered(shell)
        && !listing(shell);
    shell.proposals.set_in_view(held && clear);
}

fn without_editor(shell: &Shell) -> HashSet<String> {
    shell
        .controller
        .workspaces()
        .cards()
        .iter()
        .filter(|card| shell.panes.top_editor(&card.ws).is_none())
        .map(|card| card.ws.clone())
        .collect()
}

fn proposals_key(
    shell: &mut Shell,
    key: &Key,
    typed: Option<&str>,
    window: &Window,
    cx: &Context<'_, Shell>,
) -> KeyOutcome {
    settle(shell);
    let editable = without_editor(shell);
    shell.proposals.set_editable(editable);
    let (outcome, job) = shell.proposals.key(key, typed);
    if let Some(job) = job {
        run(job, window, cx);
    }

    outcome
}

fn run(job: Job, window: &Window, cx: &Context<'_, Shell>) {
    cx.spawn_in(window, async move |this, cx| {
        let done = cx
            .background_executor()
            .spawn(async move { job.run() })
            .await;
        this.update_in(cx, |shell, window, cx| finish(shell, done, window, cx))
            .unwrap_or_default();
    })
    .detach();
}

fn finish(shell: &mut Shell, done: Done, window: &mut Window, cx: &mut Context<'_, Shell>) {
    if let Some(edit) = shell.proposals.finish(done) {
        shell.edit_path(&edit.ws, (&edit.path, Some(edit.line)), window, cx);
    }
    cx.notify();
}

/// True when the pane used it.
pub(super) fn key(
    shell: &mut Shell,
    key: &Key,
    typed: Option<&str>,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) -> bool {
    let drawn = shell.changes.frame.get() != Frame::Absent;
    if !(focused(shell) && drawn) || shell.full_diff().is_some() {
        return false;
    }
    let plain = key.modifiers == Modifiers::NONE;
    let closes = plain && matches!(key.name.as_str(), "q" | "escape");
    let leaves = key.name == "escape" && plain && !shell.proposals.wants_escape();
    let used = !leaves && proposals_key(shell, key, typed, window, cx) == KeyOutcome::Consumed
        || drive(shell, cx, |pane| pane.key(key)) == Some(KeyOutcome::Consumed);
    if used {
        cx.notify();
        return true;
    }
    if !closes {
        return false;
    }
    if on_root(shell) {
        show_on_root(shell, false, window, cx);
    } else {
        content_host::toggle(shell, Content::Proposals, cx);
    }
    cx.notify();

    true
}

fn press_button(shell: &mut Shell, name: &str, window: &Window, cx: &mut Context<'_, Shell>) {
    let key = Key {
        name: name.to_owned(),
        modifiers: Modifiers::NONE,
    };
    proposals_key(shell, &key, None, window, cx);
    cx.notify();
}

fn place_in(pane: &DiffPane) -> Option<DiffPlace> {
    pane.state().draft_comment(Side::New).map(|line| DiffPlace {
        old: line.side == Side::Old,
        no: line.no,
    })
}

/// Hands the diff pane a key or press, and points the proposals at the line its cursor moved to.
fn drive<T>(
    shell: &mut Shell,
    cx: &Context<'_, Shell>,
    act: impl FnOnce(&mut DiffPane) -> T,
) -> Option<T> {
    reveal(shell);
    let change = shell.changes.change.as_mut()?;
    let numbered = change.numbered;
    let pane = change.pane.get_mut();
    let before = pane.state().cursor();
    let done = act(pane);
    let layout = panel_host::copy_from(pane, cx);
    let moved = pane.state().cursor() != before;
    let place = place_in(pane).filter(|_| numbered);
    if moved || shell.proposals.place().is_none() {
        shell.proposals.point(place);
    }
    shell.changes.at = shell.proposals.place();
    if let Some(layout) = layout {
        shell.keep_layout(layout, cx);
    }

    Some(done)
}

/// A press in the drawn change. One on a line writes its note.
pub(super) fn picked(shell: &mut Shell, pick: Pick, cx: &mut Context<'_, Shell>) {
    let line = matches!(pick, Pick::Line(_));
    drive(shell, cx, |pane| pane.pick(pick));
    if let Some(place) = shell.proposals.place().filter(|_| line) {
        shell.proposals.note_at(place);
    }
    cx.notify();
}

fn on_pick(cx: &Context<'_, Shell>) -> OnPick {
    let picker = cx.weak_entity();
    Rc::new(move |pick, _, cx| {
        picker
            .update(cx, |shell, cx| picked(shell, pick, cx))
            .unwrap_or_default();
    })
}

fn header(shell: &Shell, mode: Mode, cx: &Context<'_, Shell>) -> AnyElement {
    let entries = layout_switch::LAYOUTS
        .iter()
        .zip(layout_switch::LAYOUT_CONTROLS)
        .map(|(&(listed, _, name), control)| {
            let picker = on_pick(cx);
            let item = Item::new(name).checked(listed == mode);
            Entry::Item(item.on_press(control, move |window, cx| {
                picker(Pick::Command(Command::Layout(listed)), window, cx);
            }))
        })
        .collect();
    let picker = on_pick(cx);
    let layout = layout_switch::control(
        "proposals-layout",
        mode,
        &shell.launched.theme,
        move |pick, window, cx| picker(pick, window, cx),
    );
    let header = ViewHeader {
        controls: vec![Control {
            width: f32::from(size::CONTROL_BAR * 4),
            inline: layout.into_any_element(),
            entries,
        }],
        ..ViewHeader::default()
    };
    let measured = shell.changes.size.get().map(|(width, _)| width);

    header
        .draw(
            &shell.launched.theme,
            measured.unwrap_or(shell.header_row.width),
            |entries| header_row::more(shell, "proposals", entries, cx),
        )
        .into_any_element()
}

fn body(shell: &Shell, change: &Change, cx: &Context<'_, Shell>) -> AnyElement {
    let room = Rc::clone(&shell.changes.size);
    let measure = canvas(
        move |area, window, _| {
            let now = Some((f32::from(area.size.width), f32::from(area.size.height)));
            if room.replace(now) != now {
                window.request_animation_frame();
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .size_full();

    div()
        .relative()
        .flex_1()
        .min_h_0()
        .overflow_hidden()
        .child(measure)
        .child(change.pane.borrow_mut().view_picking(&on_pick(cx)))
        .into_any_element()
}

pub(super) fn area(shell: &Shell, cx: &Context<'_, Shell>) -> AnyElement {
    let frame = if requests_side::uncovered(shell) {
        Frame::Clear
    } else {
        Frame::Covered
    };
    shell.changes.frame.set(frame);
    let change = shell.changes.change.as_ref();
    let mode = change.map(|change| change.pane.borrow().state().mode());
    let held = cx.weak_entity();
    let presses: requests_view::OnPress = Rc::new(move |name, window, cx| {
        held.update(cx, |shell, cx| press_button(shell, name, window, cx))
            .unwrap_or_default();
    });
    let buttons = shell.proposals.buttons();
    let heading = shell.proposals.head();
    let named: String = heading.iter().take(2).map(ViewLine::text).collect();

    div()
        .size_full()
        .min_h_0()
        .flex()
        .flex_col()
        .debug_selector(|| "proposals-pane".to_owned())
        .capture_any_mouse_down(cx.listener(|shell, _, window, cx| {
            // a press may be aimed at the diff this has just covered, so the first only moves the keyboard
            if pending_side::covers(shell, Content::Proposals) && !focused(shell) {
                cx.stop_propagation();
                cx.notify();
            }
            take_keys(shell, window, cx);
        }))
        .children(mode.map(|mode| header(shell, mode, cx)))
        .child(
            div()
                .id(SharedString::from(named))
                .flex_none()
                .max_h(relative(0.3))
                .overflow_y_scroll()
                .child(lines_view::wrapped_block(&heading, &shell.launched.theme)),
        )
        .children(change.map(|change| body(shell, change, cx)))
        .child(
            div()
                .id("proposal-foot")
                .flex_none()
                .max_h(relative(0.5))
                .overflow_y_scroll()
                .track_scroll(&shell.changes.foot_scroll)
                .child(lines_view::wrapped_block(
                    &shell.changes.foot_lines,
                    &shell.launched.theme,
                )),
        )
        .child(
            requests_view::button_bar("proposal-button", &buttons, &shell.launched.theme, &presses)
                .p(px(f32::from(size::DRAWER_PAD))),
        )
        .into_any_element()
}
