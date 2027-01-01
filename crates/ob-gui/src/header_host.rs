//! The window glue of the PR header: its actions, merge button, apps menu, logs and peeks.

use crate::actions::{Actions, DOWN};
use crate::app_log;
use crate::apps_menu::{self, AppsMenu};
use crate::chords::under_agent;
use crate::daemon::Daemon;
use crate::indicators::{self, Kind};
use crate::indicators_view;
use crate::local_checks_view;
use crate::overlays::popover::{Input, Target};
use crate::palette_model::{self, HeaderEntry};
use crate::pr_header::{self, HeaderAction};
use crate::pr_header_view::{self, AppsBar, Bar, Failures, MergeButton, OnPress, Press};
use crate::pr_log::{self, PrLog, Source};
use crate::pr_merge::{self, Merges, Target as MergeTarget};
use crate::sides::Content;
use crate::status_bar;
use crate::tabs::Tab;
use gpui::{AnyElement, ClipboardItem, Context, KeyDownEvent, Window};
use ob_gui_api::{Header, HeaderPr, HeaderRisk};
use ob_gui_views::ActionCall;
use ob_gui_views::ViewKey;
use std::rc::Rc;
use std::time::Instant;

use super::{APP_LIMIT, Cover, REMOVAL_LIMIT, Shell, key_of, merge_actions, more_host};
use super::{
    artifacts_host, browser_host, content_host, popover_glue, proposals_side, requests_side,
    risk_host,
};

/// What the PR header keeps in the window.
#[derive(Default)]
pub(super) struct HeaderHost {
    pub(super) apps: AppsMenu,
    pub(super) merges: Merges,
    pub(super) risk: risk_host::RiskMenu,
}

pub(super) fn header(this: &Shell) -> Header {
    this.tops
        .shown
        .as_ref()
        .map_or_else(Header::default, |top| top.host.header())
}

pub(super) fn header_entries(this: &Shell) -> Vec<HeaderEntry> {
    let header = header(this);
    let focused = this.controller.panel_workspace().is_some();

    let no_apps = apps_refusal(this).is_some();

    HeaderAction::ALL
        .into_iter()
        .filter(|action| !(no_apps && *action == HeaderAction::Apps))
        .map(|action| HeaderEntry {
            action,
            reason: if focused {
                header_refusal(this, action, &header)
            } else {
                Some(palette_model::NO_WORKSPACE)
            },
        })
        .collect()
}

pub(super) fn header_action(this: &mut Shell, action: HeaderAction, cx: &Context<'_, Shell>) {
    let header = header(this);
    if let Some(reason) = header_refusal(this, action, &header) {
        this.reports.notice = Some(reason.to_owned());
        return;
    }
    let url = pr_header::lead(&header).map(|pr| pr.url.clone());
    popover_glue::feed(this, Input::Dismiss, cx);
    if matches!(
        action,
        HeaderAction::Details | HeaderAction::Merge | HeaderAction::FailedLog
    ) {
        this.diff.over.full = None;
    }
    match action {
        HeaderAction::Details => {
            if let Some(top) = this.tops.shown.as_mut() {
                this.header.apps.close();
                top.details_open = !top.details_open;
                top.log = top.log.take().filter(|_| !top.details_open);
            }
        }
        HeaderAction::CopyLink => {
            if let Some(url) = url {
                cx.write_to_clipboard(ClipboardItem::new_string(url));
            }
        }
        HeaderAction::Open => {
            if let Some(url) = url {
                cx.open_url(&url);
            }
        }
        HeaderAction::Merge => merge_press(this, &header, cx),
        HeaderAction::FailedLog => show_log(this, &header, cx),
        HeaderAction::Apps => toggle_apps(this, cx),
        HeaderAction::Checks => {
            close_panels(this);
            popover_glue::feed(this, Input::Press(Target::LocalChecks), cx);
        }
    }
}

fn header_refusal(this: &Shell, action: HeaderAction, header: &Header) -> Option<&'static str> {
    if action == HeaderAction::Apps
        && let Some(reason) = apps_refusal(this)
    {
        return Some(reason);
    }
    if action == HeaderAction::Checks
        && this
            .tops
            .shown
            .as_ref()
            .is_none_or(|top| top.checks.is_empty())
    {
        return Some("No local checks are running or queued");
    }
    action.blocked(header, merge_refusal(this)).or_else(|| {
        let down = this.reach.down();
        (action == HeaderAction::FailedLog && down).then_some(DOWN)
    })
}

/// None with no workspace open, which every header action already refuses.
pub(super) fn apps_refusal(this: &Shell) -> Option<&'static str> {
    let workspace = this.controller.panel_workspace()?;

    this.header.apps.refusal(workspace, this.reach.down())
}

fn toggle_apps(this: &mut Shell, cx: &Context<'_, Shell>) {
    let Some(workspace) = this.controller.workspaces().focused().map(str::to_owned) else {
        return;
    };
    if this.header.apps.toggle(&workspace) {
        if let Some(top) = this.tops.shown.as_mut() {
            top.details_open = false;
            top.log = None;
        }
        this.read_view(ViewKey::Apps, cx);
        this.read_view(ViewKey::Procs, cx);
    }
}

pub(super) fn press_app(this: &Shell, row: &apps_menu::Row, cx: &Context<'_, Shell>) {
    let verb = row.toggle.label();
    send_app(this, row.call(), Some((verb, row.clone())), cx);
}

pub(super) fn send_app(
    this: &Shell,
    call: ActionCall,
    row: Option<(&'static str, apps_menu::Row)>,
    cx: &Context<'_, Shell>,
) {
    let mut actions = Actions::new(this.launched.root.clone(), this.reach.daemon.clone());
    cx.spawn(async move |this, cx| {
        let done = cx
            .background_executor()
            .spawn(async move {
                actions
                    .prepare(&call)
                    .and_then(|pending| pending.within(APP_LIMIT).send())
            })
            .await;
        this.update(cx, |shell, cx| app_pressed(shell, row.as_ref(), done, cx))
            .unwrap_or_default();
    })
    .detach();
}

fn app_pressed(
    this: &mut Shell,
    row: Option<&(&'static str, apps_menu::Row)>,
    done: Result<(), String>,
    cx: &mut Context<'_, Shell>,
) {
    if let Err(refusal) = done {
        match row.filter(|_| this.open_tab() == Some(Tab::Running)) {
            Some((verb, row)) => this.running.model.failed(verb, row, &refusal),
            None => this.reports.notice = Some(refusal),
        }
    }
    this.read_view(ViewKey::Apps, cx);
    cx.notify();
}

fn show_log(this: &mut Shell, header: &Header, cx: &Context<'_, Shell>) {
    let (Some(target), Some(daemon), Some(top)) = (
        pr_log::target(header),
        &this.reach.daemon,
        this.tops.shown.as_mut(),
    ) else {
        return;
    };
    top.details_open = false;
    this.header.apps.close();
    let source = Source::Checks(target.clone());
    top.log = Some(PrLog::loading(source.clone()));
    let daemon = daemon.within(pr_log::LIMIT);
    cx.spawn(async move |this, cx| {
        let body = target.body();
        let state = cx
            .background_executor()
            .spawn(async move { pr_log::read(daemon.call_with("POST", pr_log::PATH, &body)) })
            .await;
        this.update(cx, |shell, cx| log_read(shell, &source, state, cx))
            .unwrap_or_default();
    })
    .detach();
}

fn log_read(this: &mut Shell, source: &Source, state: pr_log::State, cx: &mut Context<'_, Shell>) {
    let shown = this.tops.shown.as_mut().and_then(|top| top.log.as_mut());
    if let Some(log) = shown.filter(|log| log.source == *source) {
        log.state = state;
        if matches!(source, Source::App { .. }) {
            log.scroll.scroll_to_bottom();
        }
        cx.notify();
    }
}

fn show_app_log(this: &mut Shell, row: &apps_menu::Row, cx: &Context<'_, Shell>) {
    let Some(top) = this.tops.shown.as_mut() else {
        return;
    };
    let source = Source::App {
        label: row.label.clone(),
        path: row.log.clone(),
    };
    top.details_open = false;
    top.log = Some(PrLog::loading(source.clone()));
    this.header.apps.close();
    let path = row.log.clone();
    cx.spawn(async move |this, cx| {
        let state = cx
            .background_executor()
            .spawn(async move { app_log::read(&path) })
            .await;
        this.update(cx, |shell, cx| log_read(shell, &source, state, cx))
            .unwrap_or_default();
    })
    .detach();
}

fn close_log(this: &mut Shell) -> bool {
    this.tops
        .shown
        .as_mut()
        .and_then(|top| top.log.take())
        .is_some()
}

fn merge_refusal(this: &Shell) -> Option<&'static str> {
    pr_merge::refusal(this.link.state(), under_agent())
}

fn merge_press(this: &mut Shell, header: &Header, cx: &Context<'_, Shell>) {
    if let Ok(target) = pr_merge::target(header) {
        arm_or_merge(this, target, cx);
    }
}

fn row_pr<'a>(header: &'a Header, url: &str) -> Option<&'a HeaderPr> {
    header
        .repos
        .iter()
        .flat_map(|repo| repo.prs.iter())
        .find(|pr| pr.url == url)
}

fn row_merge(this: &mut Shell, url: &str, cx: &Context<'_, Shell>) {
    let header = header(this);
    let target = row_pr(&header, url)
        .ok_or("the PR changed; not done")
        .and_then(|pr| merge_refusal(this).map_or_else(|| pr_merge::target_of(pr), Err));
    match target {
        Ok(target) => arm_or_merge(this, target, cx),
        Err(reason) => this.reports.notice = Some(reason.to_owned()),
    }
}

fn row_draft(this: &mut Shell, url: &str, cx: &Context<'_, Shell>) {
    let header = header(this);
    let Some(ws) = this.tops.shown.as_ref().map(|top| top.host.ws().to_owned()) else {
        return;
    };
    match row_pr(&header, url).map(pr_merge::draft_call_of) {
        Some(Ok(call)) => send_pr(this, &ws, &call, cx),
        Some(Err(reason)) => this.reports.notice = Some(reason.to_owned()),
        None => this.reports.notice = Some("the PR changed; not done".to_owned()),
    }
}

/// The first press arms, the second sends.
fn arm_or_merge(this: &mut Shell, target: MergeTarget, cx: &Context<'_, Shell>) {
    let Some(target) = this.header.merges.press(target, Instant::now()) else {
        return;
    };
    let (mut actions, call) = (
        merge_actions(&this.launched.root, this.launched.settings.sock.as_deref()),
        target.call(),
    );
    cx.spawn(async move |this, cx| {
        let done = cx
            .background_executor()
            .spawn(async move { actions.post(&call) })
            .await;
        this.update(cx, |shell, cx| merge_done(shell, &target, done, cx))
            .unwrap_or_default();
    })
    .detach();
}

/// A list row's merge takes the header's presses and refusals.
pub(super) fn merge_row(this: &mut Shell, call: &ActionCall, cx: &Context<'_, Shell>) {
    let checked = merge_refusal(this).map_or_else(
        || MergeTarget::of(call).ok_or("the list names no head commit"),
        Err,
    );
    match checked {
        Ok(target) => {
            let reference = target.reference.clone();
            arm_or_merge(this, target, cx);
            if this.header.merges.armed(&reference, Instant::now()) {
                this.tabs.prs_mut().say("Press again to merge");
            }
        }
        Err(why) => this.tabs.prs_mut().say(why),
    }
}

pub(super) fn row_armed(this: &Shell, reference: &str) -> bool {
    this.header.merges.armed(reference, Instant::now())
}

fn merge_done(
    this: &mut Shell,
    target: &MergeTarget,
    done: Result<(), String>,
    cx: &mut Context<'_, Shell>,
) {
    this.header.merges.finished(target, done.is_ok());
    if let Err(refusal) = done {
        this.reports.notice = Some(refusal);
    }
    cx.notify();
}

pub(super) fn header_press(this: &mut Shell, press: Press, cx: &mut Context<'_, Shell>) {
    match press {
        Press::Toggle => header_action(this, HeaderAction::Details, cx),
        Press::Merge => header_action(this, HeaderAction::Merge, cx),
        Press::FailedLog => header_action(this, HeaderAction::FailedLog, cx),
        Press::RowMerge(url) => row_merge(this, &url, cx),
        Press::RowDraft(url) => row_draft(this, &url, cx),
        Press::CloseLog => {
            close_log(this);
        }
        Press::Close => {
            if let Some(top) = this.tops.shown.as_mut().filter(|top| !top.over_details) {
                top.details_open = false;
            }
        }
        Press::OverChecks(over) => {
            popover_glue::feed(this, Input::Over(Target::Checks, over), cx);
        }
        Press::PinChecks => {
            close_panels(this);
            popover_glue::feed(this, Input::Press(Target::Checks), cx);
        }
        Press::OverChecksPanel(over) => {
            popover_glue::feed(this, Input::OverPanel(over), cx);
        }
        Press::CloseChecks => {
            popover_glue::feed(this, Input::PressedOutside, cx);
        }
        Press::CiPanel => {
            popover_glue::feed(this, Input::PressedOutside, cx);
            content_host::show(this, Content::Ci, cx);
        }
        Press::OverDetails(over) => {
            if let Some(top) = this.tops.shown.as_mut() {
                top.over_details = over;
            }
            return;
        }
        Press::Open(url) => cx.open_url(&url),
        Press::Copy(url) => cx.write_to_clipboard(ClipboardItem::new_string(url)),
        Press::Apps => header_action(this, HeaderAction::Apps, cx),
        // These need the window, which `header_bar` has.
        Press::Browser | Press::Turns | Press::Requests | Press::Proposals => {}
        Press::CloseApps => {
            this.header.apps.close_from_outside();
        }
        Press::OverApps(over) => {
            this.header.apps.hover(over);
            return;
        }
        Press::App(row) => press_app(this, &row, cx),
        Press::AppLog(row) => show_app_log(this, &row, cx),
        Press::Indicator(act) => peek_indicator(this, act, cx),
        Press::LocalChecks(act) => peek_checks(this, act, cx),
    }
    cx.notify();
}

/// The view the open indicator popover lists.
pub(super) fn peeked_view(this: &Shell) -> Option<ViewKey> {
    let Some(Target::Indicator(kind)) = this.menus.popover.open() else {
        return None;
    };

    Some(this.tops.shown.as_ref()?.indicators.wanted(*kind))
}

/// Reads what a popover that just opened lists.
pub(super) fn opened(this: &mut Shell, cx: &Context<'_, Shell>) {
    if let Some(top) = this.tops.shown.as_mut() {
        let ws = top.host.ws().to_owned();
        top.indicators = std::mem::take(&mut top.indicators).retarget(&ws);
    }
    reread_peek(this, cx);
}

pub(super) fn reread_peek(this: &Shell, cx: &Context<'_, Shell>) {
    if let Some(key) = peeked_view(this) {
        this.read_view(key, cx);
    }
}

/// True while a menu or panel hangs where the header's hover popovers do.
pub(super) fn menu_shown(this: &Shell) -> bool {
    this.header.apps.is_shown()
        || this
            .tops
            .shown
            .as_ref()
            .is_some_and(|top| top.details_open || top.log.is_some())
}

/// A screen change leaves no menu open.
pub(super) fn close_menus(this: &mut Shell) {
    this.header.apps.close();
    if let Some(top) = this.tops.shown.as_mut() {
        top.details_open = false;
        top.log = None;
    }
    this.menus.needed.open = false;
    this.menus.milestones.open = false;
    this.more.menu.open = None;
    this.more.picker.open = None;
}

/// Closes what would lie under a pinned popover.
fn close_panels(this: &mut Shell) {
    if let Some(top) = this.tops.shown.as_mut() {
        top.details_open = false;
        top.log = None;
    }
    this.header.apps.close_from_outside();
}

fn peek_checks(this: &mut Shell, act: local_checks_view::Act, cx: &Context<'_, Shell>) {
    let input = match act {
        local_checks_view::Act::Press => {
            close_panels(this);
            Input::Press(Target::LocalChecks)
        }
        local_checks_view::Act::OverButton(over) => Input::Over(Target::LocalChecks, over),
        local_checks_view::Act::OverPanel(over) => Input::OverPanel(over),
        local_checks_view::Act::PressedOutside => Input::PressedOutside,
    };
    popover_glue::feed(this, input, cx);
}

pub(super) fn peek_indicator(
    this: &mut Shell,
    act: indicators_view::Act,
    cx: &mut Context<'_, Shell>,
) {
    let input = match act {
        // an icon opens its panel; the popover stays for the pointer
        indicators_view::Act::Press(kind) => {
            close_panels(this);
            let content = match kind {
                Kind::Inbox => Content::Inbox,
                Kind::Tasks | Kind::Criteria => Content::Tasks,
                Kind::Feedback => Content::Feedback,
            };
            content_host::toggle(this, content, cx);
            Input::Dismiss
        }
        indicators_view::Act::OverButton(kind, over) => Input::Over(Target::Indicator(kind), over),
        indicators_view::Act::OverPanel(over) => Input::OverPanel(over),
        indicators_view::Act::PressedOutside => Input::PressedOutside,
    };
    popover_glue::feed(this, input, cx);
}

fn bar_buttons(
    this: &Shell,
    workspace: &str,
    risk: &[HeaderRisk],
    cx: &Context<'_, Shell>,
) -> Vec<AnyElement> {
    [
        risk_host::button(this, workspace, risk, cx),
        artifacts_host::button(this, cx),
    ]
    .into_iter()
    .flatten()
    .collect()
}

pub(super) fn header_bar(this: &Shell, cx: &Context<'_, Shell>) -> Option<AnyElement> {
    let workspace = this.controller.workspaces().focused()?;
    let top = this.tops.shown_for(workspace)?;
    let shell = cx.weak_entity();
    let on_press: OnPress = Rc::new(move |press, window, cx| {
        shell
            .update(cx, |shell, cx| {
                if press == Press::Browser {
                    browser_host::toggle(shell, window, cx);
                } else if press == Press::Turns {
                    shell.press_turns(window, cx);
                } else if press == Press::Requests {
                    requests_side::press(shell, window, cx);
                } else if press == Press::Proposals {
                    proposals_side::press(shell, window, cx);
                } else {
                    header_press(shell, press, cx);
                }
            })
            .unwrap_or_default();
    });

    let header = top.host.header();
    let failed_log = pr_log::target(&header).is_some();
    let merge = this
        .header
        .merges
        .button(&header, Instant::now(), merge_refusal(this))
        .map(|button| MergeButton {
            label: button.label,
            disabled: button.disabled,
        });

    let down = this
        .reach
        .daemon
        .as_ref()
        .is_none_or(Daemon::is_down)
        .then_some(DOWN);
    let rows: Vec<_> = header
        .repos
        .iter()
        .flat_map(|repo| repo.prs.iter())
        .map(|pr| {
            this.header
                .merges
                .row(pr, Instant::now(), down, merge_refusal(this))
        })
        .collect();
    let menu = this.header.apps.menu(workspace);
    let uses = this.header.apps.uses(workspace);
    let fallback = top.host.headline().unwrap_or_else(|| workspace.to_owned());
    let face = this
        .controller
        .workspaces()
        .cards()
        .iter()
        .find(|card| card.ws == workspace)
        .map_or_default(|card| card.face.clone());
    let peek = match this.menus.popover.open() {
        Some(Target::Indicator(kind)) => top.indicators.shown(workspace, *kind),
        _ => None,
    };
    let strip = top.checks.strip(&header, status_bar::epoch_ms());
    let table = (this.menus.popover.open() == Some(&Target::LocalChecks))
        .then(|| top.checks.table(status_bar::epoch_ms()));
    let bar = Bar {
        checks: strip.as_ref().map(|strip| (strip, table.as_ref())),
        indicators: indicators::indicators(&face),
        peek: peek.as_ref().map(|(kind, body)| (*kind, body)),
        browser: browser_host::offered(this),
        turns: this.turns_shown(),
        requests: requests_side::waiting_in(this, workspace),
        proposals: proposals_side::waiting_in(this, workspace),
        open: top.details_open,
        failures: if this.menus.popover.open() == Some(&Target::Checks) {
            Failures::Shown(status_bar::epoch_ms())
        } else {
            Failures::Hidden
        },
        fallback: Some(&fallback),
        merge,
        rows: &rows,
        failed_log,
        log: top.log.as_ref(),
        apps: AppsBar {
            offered: apps_refusal(this).is_none(),
            menu: &menu,
            uses: uses.as_deref(),
            open: this.header.apps.is_open(workspace),
            down: this.reach.down(),
            note: this.header.apps.note(&menu),
        },
    };
    Some(pr_header_view::header(
        &header,
        bar,
        bar_buttons(this, workspace, &header.risk, cx),
        &this.launched.theme,
        &on_press,
    ))
}

/// Escape closes a popover, then a menu or panel of the header.
pub(super) fn on_log_escape(
    this: &mut Shell,
    event: &KeyDownEvent,
    window: &Window,
    cx: &Context<'_, Shell>,
) -> bool {
    !this.layers.overlay.covers()
        && !this.panel_wants_escape()
        && this.layers.cover == Cover::None
        && this.full_diff().is_none()
        && key_of(&event.keystroke).name == "escape"
        && (popover_glue::feed(this, Input::Dismiss, cx)
            || close_cursor_card(this, window)
            || this
                .header
                .apps
                .close_for(this.controller.workspaces().focused())
            || close_log(this)
            || close_details(this))
}

fn close_cursor_card(this: &mut Shell, window: &Window) -> bool {
    let shown = this
        .controller
        .peek(this.list_has_keyboard(window))
        .is_some();
    if shown {
        this.controller.stop_peeking();
    }

    shown
}

fn close_details(this: &mut Shell) -> bool {
    this.tops
        .shown
        .as_mut()
        .is_some_and(|top| std::mem::take(&mut top.details_open))
}

pub(super) fn send_pr(this: &mut Shell, ws: &str, call: &ActionCall, cx: &Context<'_, Shell>) {
    let pending = match this.reach.actions.prepare(call) {
        Ok(pending) => pending.within(REMOVAL_LIMIT),
        Err(message) => {
            this.report(message);
            return;
        }
    };
    let ws = ws.to_owned();
    cx.spawn(async move |this, cx| {
        let sent = cx
            .background_executor()
            .spawn(async move { pending.send() })
            .await;
        this.update(cx, |shell, cx| {
            sent.map_err(|message| shell.report(message))
                .unwrap_or_default();
            more_host::read_menu(shell, &ws, cx);
            cx.notify();
        })
        .unwrap_or_default();
    })
    .detach();
}
