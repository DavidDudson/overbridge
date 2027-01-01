//! A workspace's More menu and its model picker.

use crate::agent_picker;
use crate::agent_picker_view::{self, PickerPress};
use crate::chords::under_agent;
use crate::controls::button::{Button, Variant};
use crate::controls::icon_button::IconButton;
use crate::launch;
use crate::lucide::Lucide;
use crate::more_menu::{self, Facts, More, Row as MoreRow, item_url};
use crate::overlays::context_menu::{Dropped, Entry, Item};
use crate::overlays::dialog::Dialog as ConfirmDialog;
use crate::pr_merge;
use crate::tabs::Tab;
use crate::terminals::ORCHESTRATOR;
use gpui::{
    AnyElement, Context, Div, FocusHandle, IntoElement as _, WeakEntity, Window, deferred, div, px,
    rgb,
};
use gpui::{InteractiveElement as _, ParentElement as _, Styled as _};
use ob_gui_api::Token;
use ob_gui_api::control_ids::{AGENT_PICKER, AGENT_RESTART_ORCHESTRATOR, MORE_OPEN};
use ob_gui_api::metrics::space;
use ob_gui_views::{ActionCall, cleanup_call};
use ob_proto::gui::TopMenu;
use std::rc::Rc;
use std::time::Instant;

use super::{Cover, MENU_READ, Overlay, Shell, act_dialogs, header_host, project_host, split_view};

/// What the More menu and the model picker keep in the window.
#[derive(Default)]
pub(super) struct MoreHost {
    pub(super) menu: MoreMenu,
    pub(super) picker: PickerMenu,
    pub(super) top_menu: Option<(String, Result<TopMenu, String>)>,
    pub(super) cleanup_armed: Option<(String, Instant)>,
    pub(super) projects: project_host::ProjectList,
}

#[derive(Default)]
pub(super) struct MoreMenu {
    pub(super) open: Option<(String, Dropped)>,
    /// The labels the open menu was built with; its rows can change under it.
    pub(super) listed: Vec<String>,
    pub(super) was_open: bool,
    pub(super) stale: bool,
    /// The split's content picker.
    pub(super) sides: split_view::SideMenu,
}

#[derive(Default)]
pub(super) struct PickerMenu {
    pub(super) open: Option<(String, FocusHandle)>,
    pub(super) was_open: bool,
}

pub(super) fn open_more(this: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    if this.more.menu.open.is_some() {
        return;
    }
    this.more.picker.open = None;
    if this.agent_pane_hidden() {
        this.reports.notice = Some("No agent pane is showing".to_owned());
        return;
    }
    let Some(ws) = this.controller.workspaces().focused().map(str::to_owned) else {
        return;
    };
    this.reveal_agent();
    read_menu(this, &ws, cx);
    let shell = cx.entity().downgrade();
    let rows = more_rows(this, &ws);
    this.more.menu.listed = rows.iter().map(|row| row.label.clone()).collect();
    let entries: Vec<Entry> = rows
        .into_iter()
        .flat_map(|row| more_entry(&ws, row, &shell))
        .collect();
    let menu = Dropped::open(&entries, &this.launched.theme, window, cx, |shell, cx| {
        shell.more.menu.open = None;
        cx.notify();
    });
    this.more.menu.open = Some((ws, menu));
}

fn click_more(this: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    if !std::mem::take(&mut this.more.menu.was_open) {
        open_more(this, window, cx);
    }
    cx.notify();
}

fn open_picker(this: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    if this.agent_pane_hidden() {
        this.reports.notice = Some("No agent pane is showing".to_owned());
    } else if let Some(ws) = this.controller.workspaces().focused().map(str::to_owned) {
        let held = more_rows(this, &ws)
            .into_iter()
            .find(|row| row.what == More::Model)
            .and_then(|row| row.reason);
        if let Some(why) = held {
            this.reports.notice = Some(why);
        } else {
            this.reveal_agent();
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            this.more.menu.open = None;
            this.more.picker.open = Some((ws, focus));
        }
    }
    cx.notify();
}

pub(super) fn click_picker(
    this: &mut Shell,
    ws: &str,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    if !std::mem::take(&mut this.more.picker.was_open) {
        if ws == ORCHESTRATOR {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            this.more.picker.open = Some((ws.to_owned(), focus));
        } else {
            open_picker(this, window, cx);
        }
    }
    cx.notify();
}

pub(super) fn picker_press(
    this: &mut Shell,
    press: PickerPress,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    let Some((ws, _)) = this.more.picker.open.as_ref() else {
        return;
    };
    let ws = ws.clone();
    let call = match press {
        PickerPress::Choose(field, value) => this
            .settings_of(&ws)
            .and_then(|settings| agent_picker::choose(&ws, settings, field, value)),
        PickerPress::GoBack => Some(agent_picker::go_back(&ws)),
        PickerPress::Close => {
            this.more.picker.open = None;
            this.focus_pane(window, cx);
            None
        }
    };
    match call {
        Some(call) if ws == ORCHESTRATOR => {
            this.more.picker.open = None;
            this.focus_overlay(window, cx);
            ask_orchestrator_restart(this, call, window, cx);
        }
        Some(call) if send_model(this, &call) && this.sdk.running(&ws) => {
            tell_session(this, &ws, &call, cx);
        }
        Some(_) | None => {}
    }
    cx.notify();
}

/// Whether obd took the choice.
fn send_model(this: &mut Shell, call: &ActionCall) -> bool {
    match this.reach.actions.post(call) {
        Ok(()) => true,
        Err(message) => {
            this.report(message);
            false
        }
    }
}

/// The running session takes the choice too, from its next turn, and keeps the conversation.
fn tell_session(this: &mut Shell, ws: &str, call: &ActionCall, cx: &mut Context<'_, Shell>) {
    let Some(settings) = this.settings_of(ws) else {
        return;
    };
    let (model, effort) = agent_picker::changes(settings, call);
    let body = serde_json::json!({"type": "set-model", "model": model, "effort": effort});
    super::sdk_view::tell(this, ws, &body, cx);
}

fn ask_orchestrator_restart(
    this: &Shell,
    call: ActionCall,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    let Some(words) = this
        .thread
        .facts
        .settings()
        .map(|settings| agent_picker::after(settings, &call))
    else {
        return;
    };
    let shell = cx.entity().downgrade();
    ConfirmDialog::new(
        format!("Restart the orchestrator on {words}?"),
        "It keeps this conversation and restarts once the current turn ends, so a pending question is answered first.",
        "Restart",
    )
    .body(|| {
        div()
            .child("Running workspaces are not affected. The new setting re-reads the context without the prompt cache, so a long session costs more.")
            .into_any_element()
    })
    .on_press(AGENT_RESTART_ORCHESTRATOR, move |_, cx| {
        let _gone = shell.update(cx, |shell, cx| {
            send_model(shell, &call);
            cx.notify();
        });
    })
    .open(&this.launched.theme, window, cx);
}

pub(super) fn picker_button(this: &Shell, ws: &str, cx: &Context<'_, Shell>) -> Option<AnyElement> {
    let shown = agent_picker::picker(this.settings_of(ws)?, None);
    let shell = cx.entity().downgrade();
    let owner = ws.to_owned();
    let button = Button::new("agent-model", shown.words(), &this.launched.theme)
        .in_bar()
        .variant(Variant::Ghost)
        .icon(Lucide::ChevronDown)
        .on_press(AGENT_PICKER, move |_, window, cx| {
            let _gone = shell.update(cx, |shell, cx| click_picker(shell, &owner, window, cx));
        });
    let pressed = cx.weak_entity();
    let own = shown.own.then(|| {
        div()
            .size(px(f32::from(space::S6)))
            .bg(rgb(this.launched.theme.color(Token::Focus).hex()))
    });

    Some(
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(f32::from(space::S4)))
            .capture_any_mouse_down(move |_, _, cx| {
                let _gone = pressed.update(cx, |shell, _| {
                    shell.more.picker.was_open = shell.more.picker.open.is_some();
                });
            })
            .child(button)
            .children(own)
            .into_any_element(),
    )
}

pub(super) fn picker_panel(this: &Shell, ws: &str, cx: &Context<'_, Shell>) -> Option<AnyElement> {
    let (_, focus) = this
        .more
        .picker
        .open
        .as_ref()
        .filter(|(open, _)| open == ws)?;
    let repo = this
        .controller
        .workspaces()
        .cards()
        .iter()
        .find(|card| card.ws == ws)
        .and_then(|card| card.claims.first())
        .map(|claim| claim.repo.clone());
    let settings = this.settings_of(ws)?;
    let shown = if ws == ORCHESTRATOR {
        agent_picker::orchestrator(settings)
    } else {
        agent_picker::picker(settings, repo.as_deref())
    };
    let shell = cx.weak_entity();
    let on_press: agent_picker_view::OnPress = Rc::new(move |press, window, cx| {
        let _gone = shell.update(cx, |shell, cx| picker_press(shell, press, window, cx));
    });

    Some(
        deferred(
            div()
                .absolute()
                .top_full()
                .right_0()
                .child(agent_picker_view::panel(
                    &shown,
                    focus,
                    &this.launched.theme,
                    &on_press,
                )),
        )
        .into_any_element(),
    )
}

pub(super) fn more_rows(this: &Shell, ws: &str) -> Vec<MoreRow> {
    let cards = this.controller.workspaces().cards();
    let Some(card) = cards.iter().find(|card| card.ws == ws) else {
        return Vec::new();
    };
    let header = header_host::header(this);
    let menu = this.more.top_menu.as_ref().filter(|(read, _)| read == ws);

    more_menu::rows(&Facts {
        card,
        server: this.link.state(),
        header: &header,
        settings: this.heading.settings(ws),
        menu: menu.map(|(_, menu)| menu),
        armed: more_menu::armed(this.more.cleanup_armed.as_ref(), ws, Instant::now()),
        under_agent: under_agent(),
        session: this.sdk.running(ws),
    })
}

pub(super) fn read_menu(this: &Shell, ws: &str, cx: &Context<'_, Shell>) {
    let Some(daemon) = this.reach.daemon.clone() else {
        return;
    };
    let ws = ws.to_owned();
    cx.spawn(async move |this, cx| {
        let asked = ws.clone();
        let read = cx
            .background_executor()
            .spawn(async move { more_menu::read(&daemon.within(MENU_READ), &asked) })
            .await;
        this.update(cx, |shell, cx| menu_read(shell, ws, read, cx))
            .unwrap_or_default();
    })
    .detach();
}

fn menu_read(
    this: &mut Shell,
    ws: String,
    read: Result<TopMenu, String>,
    cx: &mut Context<'_, Shell>,
) {
    if this.controller.workspaces().focused() == Some(ws.as_str()) {
        let shown = more_rows(this, &ws);
        let open = this
            .more
            .menu
            .open
            .as_ref()
            .is_some_and(|(open, _)| *open == ws);
        this.more.top_menu = Some((ws.clone(), read));
        let now = more_rows(this, &ws);
        drop(ws);
        this.more.menu.stale = open && now != shown;
        cx.notify();
    }
}

fn more_from_menu(
    this: &mut Shell,
    ws: &str,
    what: &More,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    this.reports.notice = None;
    more_action(this, ws, what, window, cx);
    if !matches!(
        what,
        More::CleanUp | More::Model | More::Hold | More::AddRepo | More::Welcome
    ) {
        this.focus_pane(window, cx);
    }
    cx.notify();
}

pub(super) fn more_action(
    this: &mut Shell,
    ws: &str,
    what: &More,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    let rows = more_rows(this, ws);
    let Some(row) = rows.into_iter().find(|row| row.what == *what) else {
        return;
    };
    if let Some(reason) = row.reason {
        let why = row.note.unwrap_or(reason);
        this.reports.notice = Some(format!("{}: {why}", row.label));
        return;
    }
    let menu = this
        .more
        .top_menu
        .as_ref()
        .filter(|(read, _)| read == ws)
        .and_then(|(_, menu)| menu.as_ref().ok())
        .cloned();
    match what {
        More::Session(name) => {
            let body = serde_json::json!({"type": "send", "text": format!("/{name}")});
            super::sdk_view::tell(this, ws, &body, cx);
        }
        More::Editor => {
            if let Some(message) = menu.and_then(|menu| open_editor(menu).err()) {
                this.report(message);
            }
        }
        More::Terminal => {
            if let Some(message) = menu.and_then(|menu| open_terminal(&menu.dir).err()) {
                this.report(message);
            }
        }
        More::Item => {
            let cards = this.controller.workspaces().cards();
            let url = cards.iter().find(|card| card.ws == ws).and_then(item_url);
            if let Some(url) = url {
                cx.open_url(url);
            }
        }
        More::Button(key) => this.press_button(key, cx),
        More::Model => cx.defer_in(window, open_picker),
        More::Restart => {
            let outcome = this.controller.restart_of(ws);
            this.carry_out(outcome, window, cx);
        }
        More::Hold => act_dialogs::hold(this, ws, window, cx),
        More::AddRepo => act_dialogs::add_repo(this, ws, window, cx),
        More::Ready => match pr_merge::draft_call(&header_host::header(this)) {
            Ok(call) => {
                if let Err(message) = this.reach.actions.post(&call) {
                    this.report(message);
                }
            }
            Err(reason) => this.reports.notice = Some(reason.to_owned()),
        },
        More::Recheck => {
            if let Some(top) = this.tops.shown.as_mut() {
                top.host.force_refresh();
            }
        }
        More::Pr(act) => {
            let call = menu
                .ok_or_else(|| "Reading\u{2026}".to_owned())
                .and_then(|menu| more_menu::pr_call(&header_host::header(this), &menu, *act));
            match call {
                Ok(call) => header_host::send_pr(this, ws, &call, cx),
                Err(why) => this.reports.notice = Some(why),
            }
        }
        More::Freeze => {
            let outcome = this.controller.freeze_of(ws);
            this.carry_out(outcome, window, cx);
        }
        More::CleanUp => clean_up_press(this, ws, window, cx),
        More::Welcome => super::welcome_host::open_tab(this, window, cx),
    }
}

fn clean_up_press(this: &mut Shell, ws: &str, window: &Window, cx: &mut Context<'_, Shell>) {
    if more_menu::armed(this.more.cleanup_armed.as_ref(), ws, Instant::now()) {
        this.more.cleanup_armed = None;
        if let Err(message) = this.reach.actions.post(&cleanup_call(ws)) {
            this.report(message);
        }
        return;
    }
    this.more.cleanup_armed = Some((ws.to_owned(), Instant::now()));
    this.reports.notice = Some(format!("Press Clean up again to remove {ws}"));
    cx.defer_in(window, open_more);
}

pub(super) fn drop_hidden_picker(this: &mut Shell) {
    let orchestrators = this
        .more
        .picker
        .open
        .as_ref()
        .is_some_and(|(ws, _)| ws == ORCHESTRATOR);
    let hidden = if orchestrators {
        this.layers.overlay != Overlay::Tab(Tab::Orchestrator) || this.layers.cover != Cover::None
    } else {
        this.agent_pane_hidden()
            || this
                .controller
                .workspaces()
                .focused()
                .is_some_and(|ws| this.diff_alone(ws))
    };
    if hidden {
        this.more.picker.open = None;
    }
}

fn open_editor(menu: TopMenu) -> Result<(), String> {
    let mut argv = menu.editor.ok_or("no editor set")?.argv;
    argv.push(menu.dir.clone());

    launch::detached(&argv, &menu.dir)
}

fn open_terminal(dir: &str) -> Result<(), String> {
    let named = std::env::var("TERMINAL").ok();

    launch::detached(&launch::terminal(named.as_deref()), dir)
}

fn more_entry(ws: &str, row: MoreRow, shell: &WeakEntity<Shell>) -> Vec<Entry> {
    let (ws, shell, what) = (ws.to_owned(), shell.clone(), row.what);
    let mut item = Item::new(row.label);
    let separated = matches!(what, More::Restart | More::CleanUp);
    if what == More::CleanUp {
        item = item.destructive();
    }
    if let Some(reason) = row.reason {
        item = item.disabled(reason);
    }
    let item = item.on_press(what.control(), move |window, cx| {
        let _gone = shell.update(cx, |shell, cx| {
            more_from_menu(shell, &ws, &what, window, cx);
        });
    });

    separated
        .then_some(Entry::Separator)
        .into_iter()
        .chain([Entry::Item(item)])
        .chain(row.note.map(|note| Entry::Header(note.into())))
        .collect()
}

/// Closes the menu or picker left open for a workspace the pane no longer shows.
pub(super) fn close_elsewhere(this: &mut Shell, ws: &str) {
    if this
        .more
        .menu
        .open
        .as_ref()
        .is_some_and(|(open, _)| open != ws)
    {
        this.more.menu.open = None;
    }
    if this
        .more
        .picker
        .open
        .as_ref()
        .is_some_and(|(open, _)| open != ws)
    {
        this.more.picker.open = None;
    }
}

/// The header's More button with what hangs from it.
pub(super) fn menu_column(this: &Shell, ws: &str, cx: &Context<'_, Shell>) -> Div {
    let shell = cx.entity().downgrade();
    let button = IconButton::new("more", Lucide::Ellipsis, "More", &this.launched.theme).on_press(
        MORE_OPEN,
        move |_, window, cx| {
            let _gone = shell.update(cx, |shell, cx| click_more(shell, window, cx));
        },
    );
    let pressed = cx.weak_entity();
    let button = div()
        .capture_any_mouse_down(move |_, _, cx| {
            let _gone = pressed.update(cx, |shell, _| {
                shell.more.menu.was_open = shell.more.menu.open.is_some();
            });
        })
        .child(button);

    div()
        .relative()
        .flex_none()
        .flex()
        .flex_col()
        .items_end()
        .child(button)
        .children(
            this.more
                .menu
                .open
                .as_ref()
                .map(|(_, menu)| menu.hanging(&this.launched.theme)),
        )
        .children(picker_panel(this, ws, cx))
}
