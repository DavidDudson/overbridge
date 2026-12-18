//! Spike: terminal and diff panes as tabs in one iced window. F1/F2 switch (browser pane not ported).
mod diff;
mod term;

use iced::widget::{button, column, container, row, text};
use iced::{Element, Length, Subscription, Task, Theme, event, keyboard};

struct Shell {
    active: usize,
    term: term::TermPane,
    diff: diff::DiffPane,
}

#[derive(Debug, Clone)]
enum Msg {
    Tab(usize),
    Term(term::Msg),
    Diff(diff::Msg),
}

fn tabs(event: iced::Event, _status: event::Status, _window: iced::window::Id) -> Option<Msg> {
    match event {
        iced::Event::Keyboard(keyboard::Event::KeyPressed { key: keyboard::Key::Named(named), .. }) => match named {
            keyboard::key::Named::F1 => Some(Msg::Tab(0)),
            keyboard::key::Named::F2 => Some(Msg::Tab(1)),
            _ => None,
        },
        _ => None,
    }
}

fn update(shell: &mut Shell, msg: Msg) -> Task<Msg> {
    match msg {
        Msg::Tab(ix) => {
            shell.active = ix;
            Task::none()
        }
        Msg::Term(inner) => shell.term.update(inner).map(Msg::Term),
        Msg::Diff(inner) => {
            shell.diff.update(inner);
            Task::none()
        }
    }
}

fn subscription(shell: &Shell) -> Subscription<Msg> {
    Subscription::batch([
        shell.term.subscription().map(Msg::Term),
        shell.diff.subscription().map(Msg::Diff),
        event::listen_with(tabs),
    ])
}

fn view(shell: &Shell) -> Element<'_, Msg> {
    let tab = |ix: usize, label: &'static str| button(text(label)).padding([0, 12]).on_press(Msg::Tab(ix));
    let body = if shell.active == 0 { shell.term.view().map(Msg::Term) } else { shell.diff.view().map(Msg::Diff) };
    column![row![tab(0, "F1 terminal"), tab(1, "F2 diff")].height(24), container(body).height(Length::Fill)].into()
}

fn main() -> iced::Result {
    let pane = std::env::var("OB_PANE").ok();
    iced::application(
        move || {
            let command = std::env::var("OB_TERM_CMD").ok().map(|c| c.split_whitespace().map(str::to_owned).collect());
            let (term, focus) = term::TermPane::new(command);
            let range = std::env::var("OB_DIFF_RANGE").unwrap_or_else(|_| "HEAD~3".to_owned());
            let active = usize::from(pane.as_deref() == Some("diff"));
            (Shell { active, term, diff: diff::DiffPane::new(&range) }, focus.map(Msg::Term))
        },
        update,
        view,
    )
    .subscription(subscription)
    .theme(|_: &Shell| Theme::Dark)
    .window_size((1280.0, 760.0))
    .centered()
    .run()
}
