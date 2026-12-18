//! Terminal pane: the stock `iced_term` widget (alacritty_terminal 0.25 backend, canvas renderer).
use std::time::{Duration, Instant};

use iced::widget::container;
use iced::{Element, Font, Length, Subscription, Task, window};
use iced_term::settings::{BackendSettings, FontSettings, Settings};
use iced_term::{AlacrittyEvent, BackendCommand, Command, Event, Terminal, TerminalView};

const FONT: Font = Font::with_name("DejaVu Sans Mono");

pub struct TermPane {
    term: Terminal,
    pending_key: Option<Instant>,
    echoed: bool,
    autotype: Vec<char>,
    started: Instant,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Term(Event),
    Frame(Instant),
    Tick(Instant),
}

impl TermPane {
    pub fn new(command: Option<Vec<String>>) -> (Self, Task<Msg>) {
        let (program, args) = match command {
            Some(mut parts) if !parts.is_empty() => (parts.remove(0), parts),
            _ => (std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_owned()), Vec::new()),
        };
        let env = [("TERM", "xterm-256color"), ("COLORTERM", "truecolor")]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        let settings = Settings {
            font: FontSettings { size: 14.0, font_type: FONT, ..FontSettings::default() },
            backend: BackendSettings { program, args, env, ..BackendSettings::default() },
            ..Settings::default()
        };
        let term = Terminal::new(0, settings).unwrap_or_else(|err| {
            eprintln!("pty: {err}");
            std::process::exit(2)
        });
        let focus = TerminalView::focus(term.widget_id().clone());
        let autotype = std::env::var("OB_AUTOTYPE").map(|t| t.chars().chain(std::iter::once('\r')).collect()).unwrap_or_default();
        (Self { term, pending_key: None, echoed: false, autotype, started: Instant::now() }, focus)
    }

    pub fn subscription(&self) -> Subscription<Msg> {
        let mut subs = vec![self.term.subscription().map(Msg::Term)];
        if self.echoed {
            subs.push(window::frames().map(Msg::Frame));
        }
        if !self.autotype.is_empty() {
            subs.push(iced::time::every(Duration::from_millis(120)).map(Msg::Tick));
        }
        Subscription::batch(subs)
    }

    pub fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Term(Event::BackendCall(_, cmd)) => {
                let wake = matches!(cmd, BackendCommand::ProcessAlacrittyEvent(AlacrittyEvent::Wakeup));
                if self.term.handle(Command::ProxyToBackend(cmd)) == iced_term::actions::Action::Shutdown {
                    return iced::exit();
                }
                if wake && self.pending_key.is_some() {
                    self.echoed = true;
                }
            }
            Msg::Frame(_) => {
                if let Some(started) = self.pending_key.take() {
                    eprintln!("key_to_next_frame_us={}", started.elapsed().as_micros());
                }
                self.echoed = false;
            }
            Msg::Tick(_) => {
                if self.started.elapsed() >= Duration::from_millis(1500) && !self.autotype.is_empty() {
                    let ch = self.autotype.remove(0);
                    self.pending_key = Some(Instant::now());
                    self.term.handle(Command::ProxyToBackend(BackendCommand::Write(ch.to_string().into_bytes())));
                }
            }
        }
        Task::none()
    }

    pub fn view(&self) -> Element<'_, Msg> {
        container(TerminalView::show(&self.term).map(Msg::Term)).width(Length::Fill).height(Length::Fill).into()
    }
}
