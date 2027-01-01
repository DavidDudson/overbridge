//! No window types. Enter makes a [`Send`] job that the shell runs off the window's thread: it posts the `send` action, which puts
//! the message in the workspace's inbox, and the answer returns to [`ComposerHost::finish`].

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ob_gui_api::{Key, KeyOutcome, Modifiers, Pane as _, Size, Token};
use ob_gui_chat::{ChatSection, Composer, Intent};
use ob_gui_diff::SHIP_PROMPT;
use ob_gui_views::{ActionCall, Span, ViewLine, send_call, ship_request_call};

use crate::actions::Actions;
use crate::daemon::Daemon;
use crate::terminals::ORCHESTRATOR;

/// Wide enough never to wrap, as the window clips a long row.
const NO_WRAP: u32 = u32::MAX >> 16;

const CURSOR: char = '\u{258f}';

/// Blocking: run it on a background thread.
pub(crate) struct Send {
    call: ActionCall,
    actions: Arc<Mutex<Actions>>,
}

impl Send {
    /// Why obd did not take the message.
    pub(crate) fn run(self) -> Option<String> {
        self.actions.lock().map_or_else(
            |_| Some("Actions unavailable: action state lock failed".to_owned()),
            |mut actions| actions.post(&self.call).err(),
        )
    }
}

pub(crate) struct ComposerHost {
    ws: String,
    composer: Composer,
    actions: Arc<Mutex<Actions>>,
    note: Option<ViewLine>,
}

/// One per workspace whose composer was opened, and the orchestrator's.
#[derive(Default)]
pub(crate) struct Composers(HashMap<String, ComposerHost>);

impl Composers {
    pub(crate) fn has(&self, ws: &str) -> bool {
        self.0.contains_key(ws)
    }

    /// The composer of `ws`, made on first use.
    pub(crate) fn open(
        &mut self,
        ws: &str,
        make: impl FnOnce() -> ComposerHost,
    ) -> &mut ComposerHost {
        self.0.entry(ws.to_owned()).or_insert_with(make)
    }

    pub(crate) fn get_mut(&mut self, ws: &str) -> Option<&mut ComposerHost> {
        self.0.get_mut(ws)
    }

    pub(crate) fn retain(&mut self, listed: impl Fn(&str) -> bool) {
        self.0.retain(|ws, _| ws == ORCHESTRATOR || listed(ws));
    }
}

/// A typed character is its own name, with no Shift to fold in.
fn typed(key: &Key, text: Option<&str>) -> Key {
    let mut chars = text.into_iter().flat_map(str::chars);
    let plain = !key.modifiers.contains(Modifiers::CTRL) && !key.modifiers.contains(Modifiers::ALT);
    match (chars.next(), chars.next()) {
        (Some(ch), None) if plain && !ch.is_control() => Key {
            name: ch.to_string(),
            modifiers: Modifiers::NONE,
        },
        _ => key.clone(),
    }
}

fn with_cursor(mut lines: Vec<ViewLine>, row: usize, col: usize) -> Vec<ViewLine> {
    let Some(line) = lines.get_mut(row) else {
        return lines;
    };
    let mut cells: Vec<(char, Token)> = line
        .spans
        .iter()
        .flat_map(|span| span.text.chars().map(|ch| (ch, span.token)))
        .collect();
    cells.insert(col.min(cells.len()), (CURSOR, Token::Signal));
    let mut spans: Vec<Span> = Vec::new();
    for (ch, token) in cells {
        match spans.last_mut() {
            Some(last) if last.token == token => last.text.push(ch),
            Some(_) | None => spans.push(Span::new(ch.to_string(), token)),
        }
    }
    line.spans = spans;

    lines
}

impl ComposerHost {
    pub(crate) fn new(
        section: &ChatSection,
        ws: &str,
        root: PathBuf,
        daemon: Option<Daemon>,
    ) -> Self {
        Self {
            ws: ws.to_owned(),
            composer: Composer::new(
                section,
                Size {
                    width: NO_WRAP,
                    height: 1,
                },
            ),
            actions: Arc::new(Mutex::new(Actions::new(root, daemon))),
            note: None,
        }
    }

    pub(crate) fn key(&mut self, key: &Key, text: Option<&str>) -> (KeyOutcome, Vec<Send>) {
        let outcome = self.composer.key(&typed(key, text));
        let mut sends = Vec::new();
        while let Some(intent) = self.composer.take_intent() {
            match intent {
                Intent::Send(message) => {
                    self.note = None;
                    sends.push(Send {
                        call: message_call(&self.ws, &message),
                        actions: Arc::clone(&self.actions),
                    });
                }
                Intent::Interrupt | Intent::CycleMode | Intent::CycleModel => {
                    self.note = Some(ViewLine::plain(
                        "Server has no action for interrupt, mode or model changes yet",
                        Token::InkMuted,
                    ));
                }
            }
        }

        (outcome, sends)
    }

    pub(crate) fn is_blank(&self) -> bool {
        self.composer.text().trim().is_empty()
    }

    pub(crate) fn finish(&mut self, note: Option<&str>) {
        self.note = note.map(ViewLine::fault);
    }

    pub(crate) fn lines(&mut self) -> Vec<ViewLine> {
        let view = self.composer.view();
        let mut lines = with_cursor(view.lines, view.cursor_row, view.cursor_col);
        if !view.suggestions.is_empty() {
            lines.push(ViewLine::plain(
                view.suggestions.join("  "),
                Token::InkMuted,
            ));
        }
        if view.queued > 0 {
            lines.push(ViewLine::plain(
                format!("{} queued", view.queued),
                Token::InkMuted,
            ));
        }
        lines.extend(self.note.clone());

        lines
    }
}

/// A typed ship request goes to obd as one a person made, so it is signed.
fn message_call(ws: &str, message: &str) -> ActionCall {
    if ws != ORCHESTRATOR && message.trim() == SHIP_PROMPT {
        ship_request_call(ws)
    } else {
        send_call(ws, message)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    use std::path::Path;

    use super::*;
    use crate::test_obd::fake_obd;

    const OK: &str = r#"{"id":"act-1","status":"ok"}"#;

    fn host(dir: &Path, daemon: Daemon) -> ComposerHost {
        ComposerHost::new(&ChatSection::default(), "ws1", dir.to_owned(), Some(daemon))
    }

    fn type_text(host: &mut ComposerHost, text: &str) {
        for ch in text.chars() {
            let name = if ch == ' ' {
                "space".to_owned()
            } else {
                ch.to_lowercase().to_string()
            };
            let modifiers = if ch.is_uppercase() {
                Modifiers::SHIFT
            } else {
                Modifiers::NONE
            };
            host.key(&Key { name, modifiers }, Some(&ch.to_string()));
        }
    }

    fn enter(host: &mut ComposerHost) -> Vec<Send> {
        host.key(
            &Key {
                name: "enter".to_owned(),
                modifiers: Modifiers::NONE,
            },
            Some("\n"),
        )
        .1
    }

    #[test]
    fn typed_text_is_sent_as_one_send_action_to_the_workspace() {
        let dir = PathBuf::from("/tmp").join(format!("obg-compose-{}", std::process::id()));
        let (daemon, posted) = fake_obd(&dir, OK, "{}");
        let mut host = host(&dir, daemon);

        type_text(&mut host, "Fix it: now!");
        let sends = enter(&mut host);
        let notes: Vec<_> = sends.into_iter().map(Send::run).collect();

        let sent = posted.lock().expect("lock").clone();
        std::fs::remove_dir_all(&dir).unwrap_or_default();
        assert_eq!(notes, [None]);
        assert_eq!(
            sent.iter()
                .map(|body| (body["action"].clone(), body["args"].clone()))
                .collect::<Vec<_>>(),
            vec![(
                Value::from("send"),
                serde_json::json!({ "workspace": "ws1", "text": "Fix it: now!" })
            )]
        );
    }

    #[test]
    fn a_ship_request_to_the_orchestrator_is_sent_as_typed() {
        let sent = message_call(ORCHESTRATOR, SHIP_PROMPT);

        assert_eq!(sent, send_call("@root", SHIP_PROMPT));
    }

    #[test]
    fn a_refused_message_is_shown_under_the_text() {
        let dir = PathBuf::from("/tmp").join(format!("obg-compose-no-{}", std::process::id()));
        let (daemon, _posted) = fake_obd(
            &dir,
            r#"{"id":"act-1","status":"failed","error":"-x is an option"}"#,
            "{}",
        );
        let mut host = host(&dir, daemon);

        type_text(&mut host, "-x");
        let sends = enter(&mut host);
        let note = sends.into_iter().map(Send::run).next().flatten();
        host.finish(note.as_deref());

        let shown = host.lines().last().map(ViewLine::text);
        std::fs::remove_dir_all(&dir).unwrap_or_default();
        assert_eq!(shown.as_deref(), Some("! -x is an option"));
    }

    #[test]
    fn the_cursor_bar_sits_in_front_of_its_cell() {
        let lines = vec![ViewLine {
            spans: vec![Span::new("> ", Token::Signal), Span::new("abc", Token::Ink)],
            selected: false,
        }];

        let drawn: Vec<String> = [(0, 2), (0, 5), (0, 99), (7, 0)]
            .into_iter()
            .map(|(row, col)| {
                with_cursor(lines.clone(), row, col)
                    .first()
                    .map_or_default(ViewLine::text)
            })
            .collect();

        assert_eq!(
            drawn,
            ["> \u{258f}abc", "> abc\u{258f}", "> abc\u{258f}", "> abc"]
        );
    }
}
