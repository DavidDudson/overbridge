//! The fake session host's state: what each terminal shows and when its script moves on. Nothing runs, and output is
//! released only by typed Enter or a flow step, so the same requests always give the same bytes.

use std::collections::BTreeMap;
use std::sync::mpsc;

use serde_json::Value;

use crate::reply::Table;
use crate::scenario::Scenario;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cue {
    /// Enter typed into this session.
    Enter,
    /// `Server::advance` or `POST /fixture/advance/<name>`.
    Advance(&'static str),
}

#[derive(Debug)]
struct Beat {
    cue: Cue,
    prints: &'static str,
    /// The step this beat triggers once printed, as an advance of that name.
    then: Option<&'static str>,
}

/// Beats play once each, in order.
#[derive(Debug)]
struct Script {
    opens: &'static str,
    beats: &'static [Beat],
}

const AGENT: Script = Script {
    opens: "Demo agent. Nothing here runs.\r\nDescribe the task and press Enter.\r\n\r\n> ",
    beats: &[
        Beat {
            cue: Cue::Enter,
            prints: "* Reading src/planner/retry.rs\r\n",
            then: None,
        },
        Beat {
            cue: Cue::Advance("agent-edit"),
            prints: "* Edited src/planner/retry.rs (+3 -1)\r\n* Tests passed\r\n\r\nOpen a pull request? Press Enter.\r\n> ",
            then: None,
        },
        Beat {
            cue: Cue::Enter,
            prints: "* Committed and pushed.\r\n\r\n> ",
            then: Some("pr-opened"),
        },
    ],
};

const SHELL: Script = Script {
    opens: "No process runs in the stub.\r\n$ ",
    beats: &[],
};

/// Where the input stands in a key's escape sequence, which is dropped rather than echoed.
#[derive(Debug, Default, Clone, Copy)]
enum Escape {
    #[default]
    Outside,
    Started,
    Sequence,
}

#[derive(Debug)]
struct Session {
    beats: &'static [Beat],
    next: usize,
    /// Everything printed, replayed to a client that attaches. Neither this nor a viewer's channel is capped: only a
    /// person or a scripted flow types into the stub.
    shown: Vec<u8>,
    /// Characters on the line being typed, which is as far as Backspace goes.
    typed: usize,
    escape: Escape,
    viewers: Vec<mpsc::Sender<Vec<u8>>>,
}

impl Session {
    fn new(script: &Script) -> Self {
        Self {
            beats: script.beats,
            next: 0,
            shown: script.opens.as_bytes().to_vec(),
            typed: 0,
            escape: Escape::Outside,
            viewers: Vec::new(),
        }
    }

    fn print(&mut self, bytes: &[u8]) {
        self.shown.extend_from_slice(bytes);
        self.viewers
            .retain(|viewer| viewer.send(bytes.to_vec()).is_ok());
    }

    /// The next beat when `cue` releases it, moving past it.
    fn take(&mut self, cue: Cue) -> Option<&'static Beat> {
        let beat = self.beats.get(self.next).filter(|beat| beat.cue == cue)?;
        self.next = self.next.saturating_add(1);

        Some(beat)
    }

    /// Echoes `bytes` and returns the steps the lines it completed trigger.
    fn input(&mut self, bytes: &[u8]) -> Vec<&'static str> {
        let mut echo = Vec::new();
        let steps = bytes
            .iter()
            .filter_map(|&byte| self.key(byte, &mut echo))
            .collect();
        // the window sends a key's whole sequence at once, so an Escape that ends the input was pressed alone
        if matches!(self.escape, Escape::Started) {
            self.escape = Escape::Outside;
        }
        if !echo.is_empty() {
            self.print(&echo);
        }

        steps
    }

    /// Adds what one typed byte shows to `echo`, and returns the step a completed line triggers.
    fn key(&mut self, byte: u8, echo: &mut Vec<u8>) -> Option<&'static str> {
        match (self.escape, byte) {
            (Escape::Outside, 0x1b) => self.escape = Escape::Started,
            (Escape::Started, b'[' | b'O') => self.escape = Escape::Sequence,
            (Escape::Started, _) | (Escape::Sequence, 0x40..=0x7e) => self.escape = Escape::Outside,
            (Escape::Outside, b'\r') => return self.enter(echo),
            (Escape::Outside, 0x08 | 0x7f) => self.rub_out(echo),
            (Escape::Sequence, _) | (Escape::Outside, 0x00..=0x1f) => {}
            (Escape::Outside, _) => {
                // a UTF-8 continuation byte belongs to the character already counted
                if byte & 0xc0 != 0x80 {
                    self.typed = self.typed.saturating_add(1);
                }
                echo.push(byte);
            }
        }

        None
    }

    fn enter(&mut self, echo: &mut Vec<u8>) -> Option<&'static str> {
        self.typed = 0;
        echo.extend_from_slice(b"\r\n");
        let beat = self.take(Cue::Enter)?;
        echo.extend_from_slice(beat.prints.as_bytes());

        beat.then
    }

    fn rub_out(&mut self, echo: &mut Vec<u8>) {
        if self.typed > 0 {
            self.typed = self.typed.saturating_sub(1);
            echo.extend_from_slice(b"\x08 \x08");
        }
    }
}

/// The scenarios whose workspaces have a running agent.
const fn scripted(scenario: Scenario) -> bool {
    matches!(scenario, Scenario::Demo | Scenario::Orchestrator)
}

/// The session of `ws`'s agent; `@root` is the orchestrator tab's.
fn agent_session(ws: &str) -> String {
    format!("agent-{}", ws.trim_start_matches('@'))
}

fn agents(scenario: Scenario, table: &Table) -> Vec<(String, String)> {
    if !scripted(scenario) {
        return Vec::new();
    }
    let sidebar: Value = table
        .get("/view/sidebar")
        .and_then(|reply| serde_json::from_str(&reply.body).ok())
        .unwrap_or_default();

    sidebar
        .get("workspaces")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|card| card.get("ws")?.as_str())
        .chain(["@root", crate::data::REVIEW_WS])
        .map(|ws| (ws.to_owned(), agent_session(ws)))
        .collect()
}

/// The id `POST /agent/ensure/<ws>` answers with; none when `ws` has no agent.
pub(crate) fn ensure(scenario: Scenario, table: &Table, ws: &str) -> Option<String> {
    agents(scenario, table)
        .into_iter()
        .find_map(|(name, id)| (name == ws).then_some(id))
}

/// Sessions open on first use: a workspace's agent where the scenario has one, and whatever the window spawns.
#[derive(Debug, Default)]
pub(crate) struct Host {
    sessions: BTreeMap<String, Session>,
}

impl Host {
    fn open(&mut self, scenario: Scenario, table: &Table, id: &str) -> Option<&mut Session> {
        if !self.sessions.contains_key(id)
            && agents(scenario, table).iter().any(|(_, agent)| agent == id)
        {
            self.sessions.insert(id.to_owned(), Session::new(&AGENT));
        }

        self.sessions.get_mut(id)
    }

    /// Every running session's id.
    pub(crate) fn list(&self, scenario: Scenario, table: &Table) -> Vec<String> {
        let mut ids: Vec<String> = agents(scenario, table)
            .into_iter()
            .map(|(_, id)| id)
            .chain(self.sessions.keys().cloned())
            .collect();
        ids.sort_unstable();
        ids.dedup();

        ids
    }

    /// Records a terminal the window asked for; no program starts.
    pub(crate) fn spawn(&mut self, id: &str) {
        self.sessions.insert(id.to_owned(), Session::new(&SHELL));
    }

    /// What the screen holds and then each later chunk; none for an unknown session.
    pub(crate) fn attach(
        &mut self,
        scenario: Scenario,
        table: &Table,
        id: &str,
    ) -> Option<(Vec<u8>, mpsc::Receiver<Vec<u8>>)> {
        let session = self.open(scenario, table, id)?;
        let (tx, rx) = mpsc::channel();
        session.viewers.push(tx);

        Some((session.shown.clone(), rx))
    }

    /// The steps the typed lines trigger; none for an unknown session.
    pub(crate) fn input(
        &mut self,
        scenario: Scenario,
        table: &Table,
        id: &str,
        bytes: &[u8],
    ) -> Option<Vec<&'static str>> {
        Some(self.open(scenario, table, id)?.input(bytes))
    }

    /// Releases the next chunk of each session waiting on `name`. False when none was.
    pub(crate) fn advance(&mut self, name: &str) -> bool {
        let mut played = false;
        for session in self.sessions.values_mut() {
            let waiting = session
                .beats
                .get(session.next)
                .and_then(|beat| match beat.cue {
                    Cue::Advance(cue) if cue == name => session.take(Cue::Advance(cue)),
                    Cue::Advance(_) | Cue::Enter => None,
                });
            if let Some(beat) = waiting {
                session.print(beat.prints.as_bytes());
                played = true;
            }
        }

        played
    }

    /// Ends the session, closing each attached stream.
    pub(crate) fn end(&mut self, id: &str) {
        self.sessions.remove(id);
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn typing_is_echoed_without_the_keys_that_print_nothing() {
        for (typed, echoed) in [
            (&b"hi"[..], &b"hi"[..]),
            (b"a\x1b[Ab\x1bOPc\x1bxd\x07", b"abcd"),
            (b"\x7fa\x7f\x7f", b"a\x08 \x08"),
            (b"\x1b", b""),
            (b"\xc3\xa9\x7f\x7f", b"\xc3\xa9\x08 \x08"),
        ] {
            let mut session = Session::new(&SHELL);

            assert_eq!(session.input(typed), Vec::<&str>::new());
            assert_eq!(session.input(b"."), Vec::<&str>::new());
            assert_eq!(
                session.shown.strip_prefix(SHELL.opens.as_bytes()),
                Some([echoed, b"."].concat().as_slice())
            );
        }
    }

    #[test]
    fn each_beat_plays_once_and_only_on_its_cue() {
        let mut host = Host::default();
        host.spawn("sh");
        host.sessions
            .insert("agent".to_owned(), Session::new(&AGENT));
        let next = |host: &Host| host.sessions.get("agent").map(|session| session.next);
        let enter = |host: &mut Host| {
            host.sessions
                .get_mut("agent")
                .map(|session| session.input(b"\r"))
        };

        assert!(
            !host.advance("agent-edit"),
            "the first beat waits for Enter"
        );
        assert_eq!(enter(&mut host), Some(vec![]));
        assert_eq!(enter(&mut host), Some(vec![]));
        assert_eq!(next(&host), Some(1), "Enter does not skip the flow step");
        assert!(host.advance("agent-edit"));
        assert!(!host.advance("agent-edit"));
        assert_eq!(enter(&mut host), Some(vec!["pr-opened"]));
        assert_eq!(enter(&mut host), Some(vec![]));
    }
}
