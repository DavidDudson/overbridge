//! The server link as the shell drives it: starts the list stream and carries out what
//! `link_host.rs` asks.

use std::time::{Instant, SystemTime};

use gpui::{Context, Task};

use super::link_host::Effect;
use super::{Shell, listen, start_link};
use crate::lines_view;
use crate::worker::{Link, Settings, Signal};

pub(super) fn listening(settings: &Settings, cx: &Context<'_, Shell>) -> Option<(Link, Task<()>)> {
    start_link(None, settings).map(|link| {
        let listening = listen(link.events.clone(), cx);
        (link, listening)
    })
}

pub(super) fn on_stream(shell: &mut Shell, signal: Signal, cx: &mut Context<'_, Shell>) {
    for effect in shell.link.signal(signal, Instant::now(), SystemTime::now()) {
        match effect {
            Effect::ForgetOlderServer => {
                lines_view::set_server_older(false);
            }
            Effect::SetDown(down) => {
                set_down(shell, down);
                cx.notify();
            }
        }
    }
}

fn set_down(shell: &mut Shell, down: bool) {
    if let Some(daemon) = &shell.reach.daemon {
        daemon.set_down(down);
    }
    if let Some(top) = shell.tops.shown.as_mut().or(shell.tops.parked.as_mut()) {
        top.host.set_down(down);
    }
}
