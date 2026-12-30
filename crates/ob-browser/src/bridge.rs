//! The browser pane wired to a live CDP session.
//!
//! [`Bridge::pump`](Bridge::pump) is the one call the GUI's tick makes, and it never blocks.

use std::path::Path;
use std::sync::Arc;

use base64::Engine as _;
use base64::alphabet;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};

use ob_gui_api::Size;
use serde_json::{Value, json};

use crate::cdp::Message;
use crate::input::copy_request;
use crate::pane::{BrowserPane, Frame};
use crate::pick::{Answer, Query};
use crate::screencast::ScreencastConfig;
use crate::session::{CdpSession, SessionError};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pumped {
    pub frames: usize,
    /// The selection a [`BrowserPane::copy`] asked for; none when nothing was selected.
    pub copied: Option<String>,
    /// Answers to [`Bridge::ask`], with its token.
    pub answers: Vec<(u64, Answer)>,
}

#[derive(Clone, Debug)]
struct Page {
    session: String,
    target: String,
    url: String,
}

/// One thing an agent did, and how long it was until the next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub what: String,
    /// None for the newest.
    pub took_ms: Option<u64>,
}

/// Who has a held browser, and what the agent did with it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Drive {
    pub driving: bool,
    /// The user stopped the agents and has not handed the browser back.
    pub stopped: bool,
    /// Oldest first; a long run keeps only the newest.
    pub steps: Vec<Step>,
    /// Every step of the run.
    pub count: usize,
}

impl Drive {
    fn of(params: &Value) -> Self {
        let flag = |name| params.get(name).and_then(Value::as_bool) == Some(true);
        // a holder from before Stop reports no `stopped`: locking behind a Stop it drops would mislead
        let can_stop = params.get("stopped").is_some();
        let steps: Vec<Step> = params
            .get("steps")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|step| {
                Some(Step {
                    what: step.get("what")?.as_str()?.to_owned(),
                    took_ms: step.get("ms").and_then(Value::as_u64),
                })
            })
            .collect();
        let count = params
            .get("count")
            .and_then(Value::as_u64)
            .and_then(|count| usize::try_from(count).ok())
            .unwrap_or(steps.len());

        Self {
            driving: can_stop && flag("driving"),
            stopped: flag("stopped"),
            steps,
            count,
        }
    }
}

#[derive(Debug)]
pub struct Bridge {
    session: CdpSession,
    pane: BrowserPane,
    /// Every page the browser attached, oldest first.
    pages: Vec<Page>,
    /// The shown page's session; the pane's requests wait for one.
    page: Option<String>,
    /// The page's main frame, whose id is the target's.
    frame: Option<String>,
    /// The holder's browser, when the session is a held one.
    held_pid: Option<u32>,
    wanted: Option<String>,
    drive: Drive,
    /// The id of the copy the browser has yet to answer.
    copy: Option<u64>,
    /// Questions not yet written, and those the browser has yet to answer, by message id.
    asking: Vec<(u64, Query)>,
    asked: Vec<(u64, u64, Query)>,
    tokens: u64,
}

impl Bridge {
    /// # Errors
    ///
    /// The browser could not be started or its pipe is closed.
    pub fn start(
        program: String,
        args: Vec<String>,
        env: Vec<(String, String)>,
        config: ScreencastConfig,
    ) -> Result<Self, SessionError> {
        Self::attach(CdpSession::start(program, args, env)?, config)
    }

    /// Shows the browser a holder serves on `socket`, as the user's client.
    ///
    /// # Errors
    ///
    /// Nothing listens there.
    pub fn connect(socket: &Path, config: ScreencastConfig) -> Result<Self, SessionError> {
        let mut session = CdpSession::connect(socket)?;

        session.send("Overbridge.hello", &json!({"role": "user"}))?;

        Self::attach(session, config)
    }

    fn attach(mut session: CdpSession, config: ScreencastConfig) -> Result<Self, SessionError> {
        // the pipe is the browser's own endpoint: a page answers only inside a session the browser attaches
        session.send(
            "Target.setAutoAttach",
            &json!({"autoAttach": true, "waitForDebuggerOnStart": false, "flatten": true}),
        )?;

        Ok(Self {
            session,
            pane: BrowserPane::new(config),
            pages: Vec::new(),
            page: None,
            frame: None,
            held_pid: None,
            wanted: None,
            drive: Drive::default(),
            copy: None,
            asking: Vec::new(),
            asked: Vec::new(),
            tokens: 0,
        })
    }

    /// The browser's process group leader; `None` until a holder has named its own.
    #[must_use]
    pub fn pid(&self) -> Option<u32> {
        self.session.pid().or(self.held_pid)
    }

    /// Only a held browser can say; otherwise nothing drives it.
    #[must_use]
    pub const fn drive(&self) -> &Drive {
        &self.drive
    }

    /// Takes the browser back: every agent request is refused from now on.
    ///
    /// # Errors
    ///
    /// The browser closed its pipe.
    pub fn stop(&mut self) -> Result<(), SessionError> {
        self.session.send("Overbridge.stop", &json!({}))?;

        Ok(())
    }

    /// Lets the agents use the browser again.
    ///
    /// # Errors
    ///
    /// The browser closed its pipe.
    pub fn resume(&mut self) -> Result<(), SessionError> {
        self.session.send("Overbridge.resume", &json!({}))?;

        Ok(())
    }

    fn take_drive(&mut self, params: &Value) {
        self.drive = Drive::of(params);
        self.pane.lock(self.drive.driving);
    }

    pub const fn pane(&mut self) -> &mut BrowserPane {
        &mut self.pane
    }

    /// Queues a question for the next pump; its answer carries the token returned.
    pub fn ask(&mut self, query: Query) -> u64 {
        self.tokens = self.tokens.wrapping_add(1);
        self.asking.push((self.tokens, query));

        self.tokens
    }

    /// Waits up to `wait_ms` for the first message only, so the GUI's tick passes 0.
    ///
    /// # Errors
    ///
    /// The browser exited or closed its pipe.
    pub fn pump(&mut self, now_ms: u64, wait_ms: u64) -> Result<Pumped, SessionError> {
        let mut pumped = Pumped::default();

        self.pane.tick(now_ms);

        let first = self.session.next(wait_ms)?;

        for message in first.into_iter().chain(self.session.drain()).flatten() {
            self.take(message, &mut pumped);
        }

        if let Some(page) = self.page.as_deref() {
            for request in self.pane.take_requests() {
                let copies = request == copy_request();
                let id = self
                    .session
                    .send_in(Some(page), request.method, &request.params)?;

                self.copy = copies.then_some(id).or(self.copy);
            }
            for (token, query) in std::mem::take(&mut self.asking) {
                let request = query.request();
                let id = self
                    .session
                    .send_in(Some(page), request.method, &request.params)?;

                self.asked.push((id, token, query));
            }
        }

        Ok(pumped)
    }

    /// The first page to attach is shown; a held browser's later ones wait for an agent to act on them.
    fn attached(&mut self, params: &Value) {
        let text = |pointer: &str| params.pointer(pointer).and_then(Value::as_str);

        if text("/targetInfo/type") != Some("page") {
            return;
        }

        let Some(session) = text("/sessionId") else {
            return;
        };
        let target = text("/targetInfo/targetId").unwrap_or_default();

        self.pages.push(Page {
            session: session.to_owned(),
            target: target.to_owned(),
            url: text("/targetInfo/url").unwrap_or_default().to_owned(),
        });

        if self.page.is_none() || self.wanted.as_deref() == Some(target) {
            self.show(self.pages.len().saturating_sub(1));
        }
    }

    fn detached(&mut self, params: &Value) {
        let Some(session) = params.get("sessionId").and_then(Value::as_str) else {
            return;
        };

        self.pages.retain(|page| page.session != session);

        if self.page.as_deref() == Some(session) {
            self.page = None;
            self.frame = None;
            self.show(0);
        }
    }

    /// Makes the page at `index` the one streamed and typed into.
    fn show(&mut self, index: usize) {
        let Some(page) = self.pages.get(index).cloned() else {
            return;
        };

        if self.page.as_deref() == Some(page.session.as_str()) {
            return;
        }

        let streaming = self.pane.streaming();

        if streaming {
            self.pane.shown(false);
        }

        if let Some(old) = self.page.take() {
            for request in self.pane.take_requests() {
                self.tell(&old, request.method, &request.params);
            }
            self.tell(&old, "Page.disable", &json!({}));
        }

        self.tell(&page.session, "Page.enable", &json!({}));

        // a page behind another draws no frames
        self.tell(&page.session, "Page.bringToFront", &json!({}));

        // The pane already has the address of a browser we started; a held one may have moved on.
        if self.session.pid().is_none() && !page.url.is_empty() {
            self.pane.navigated(&page.url);
        }

        self.page = Some(page.session);
        self.frame = Some(page.target);
        self.pane.emulate_again();

        if streaming {
            self.pane.shown(true);
        }
    }

    /// A closed pipe shows at the next pump.
    fn tell(&mut self, page: &str, method: &str, params: &Value) {
        self.session
            .send_in(Some(page), method, params)
            .unwrap_or_default();
    }

    fn driven(&mut self, params: &Value) {
        self.take_drive(params);

        let target = params.get("targetId").and_then(Value::as_str);

        if let Some(index) = self
            .pages
            .iter()
            .position(|page| Some(page.target.as_str()) == target)
        {
            self.show(index);
        }
    }

    fn answered(&mut self, id: u64, outcome: Result<Value, String>, pumped: &mut Pumped) {
        if self.copy == Some(id) {
            self.copy = None;
            pumped.copied = outcome.ok().as_ref().and_then(selected);
        } else if let Some(at) = self.asked.iter().position(|(asked, ..)| *asked == id) {
            let (_, token, query) = self.asked.swap_remove(at);
            let result = outcome.unwrap_or_default();

            pumped.answers.push((token, query.answer(&result)));
        }
    }

    fn take(&mut self, message: Message, pumped: &mut Pumped) {
        let (method, params) = match message {
            Message::Event { method, params } => (method, params),
            Message::Response { id, outcome } => {
                self.answered(id, outcome, pumped);

                return;
            }
        };

        if method == "Target.attachedToTarget" {
            self.attached(&params);
        } else if method == "Target.detachedFromTarget" {
            self.detached(&params);
        } else if method == "Overbridge.driving" {
            self.driven(&params);
        } else if method == "Overbridge.hello" {
            self.held_pid = params
                .get("pid")
                .and_then(Value::as_u64)
                .and_then(|pid| u32::try_from(pid).ok());
            self.take_drive(&params);
            self.wanted = params
                .get("targetId")
                .and_then(Value::as_str)
                .map(str::to_owned);
        } else if method == "Page.screencastFrame"
            && let Some(frame) = frame_of(&params)
        {
            self.pane.frame(frame);
            pumped.frames = pumped.frames.saturating_add(1);
        } else if method == "Page.frameNavigated"
            && let Some(url) = top_frame_url(&params)
        {
            self.pane.navigated(url);
        } else if method == "Page.navigatedWithinDocument"
            && let Some(url) = moved_url(&params, self.frame.as_deref())
        {
            self.pane.navigated(url);
        }
    }
}

fn selected(answer: &Value) -> Option<String> {
    answer
        .pointer("/result/value")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// A frame with a parent is not the address bar's.
fn top_frame_url(params: &Value) -> Option<&str> {
    let frame = params.get("frame")?;

    if frame.get("parentId").is_some() {
        return None;
    }

    frame.get("url")?.as_str()
}

/// A single-page app's move inside the main frame, which loads no document.
fn moved_url<'a>(params: &'a Value, main: Option<&str>) -> Option<&'a str> {
    let frame = params.get("frameId")?.as_str()?;

    (Some(frame) == main)
        .then(|| params.get("url")?.as_str())
        .flatten()
}

/// `None` when the data or ids are unusable.
fn frame_of(params: &Value) -> Option<Frame> {
    let jpeg = base64_decode(params.get("data")?.as_str()?)?;
    let metadata = params.get("metadata")?;

    Some(Frame {
        session_id: params.get("sessionId")?.as_i64()?,
        jpeg: Arc::from(jpeg),
        page: Size {
            width: pixels(metadata.get("deviceWidth")?)?,
            height: pixels(metadata.get("deviceHeight")?)?,
        },
    })
}

/// Chromium sends a size as an integer or a float.
fn pixels(value: &Value) -> Option<u32> {
    value.as_u64().map_or_else(
        || format!("{:.0}", value.as_f64()?).parse().ok(),
        |whole| u32::try_from(whole).ok(),
    )
}

/// Standard base64, padding optional, read up to the first `=`; `None` on any other byte or an impossible length.
fn base64_decode(text: &str) -> Option<Vec<u8>> {
    const LENIENT: GeneralPurpose = GeneralPurpose::new(
        &alphabet::STANDARD,
        GeneralPurposeConfig::new()
            .with_decode_padding_mode(DecodePaddingMode::Indifferent)
            .with_decode_allow_trailing_bits(true),
    );

    LENIENT.decode(text.split('=').next()?).ok()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn base64_decodes_with_and_without_padding() {
        assert_eq!(base64_decode("aGk="), Some(b"hi".to_vec()));
        assert_eq!(base64_decode("aGVsbG8"), Some(b"hello".to_vec()));
        assert_eq!(base64_decode("/9j/"), Some(vec![0xff, 0xd8, 0xff]));
        assert_eq!(base64_decode("a b"), None);
        assert_eq!(base64_decode("aGk=??"), Some(b"hi".to_vec()));
        assert_eq!(base64_decode("aGl"), Some(b"hi".to_vec()));
        assert_eq!(base64_decode("aGVsb"), None);
    }

    #[test]
    fn a_screencast_frame_event_becomes_a_pane_frame() {
        let frame = frame_of(&json!({
            "data": "/9j/",
            "sessionId": 3,
            "metadata": {"deviceWidth": 1280, "deviceHeight": 720.4}
        }))
        .unwrap();

        assert_eq!(
            (frame.session_id, &*frame.jpeg, frame.page),
            (
                3,
                &[0xff, 0xd8, 0xff][..],
                Size {
                    width: 1280,
                    height: 720
                }
            )
        );
        assert!(frame_of(&json!({"data": "!!", "sessionId": 3, "metadata": {}})).is_none());
    }

    #[test]
    fn a_copy_answers_with_the_selection_or_nothing() {
        let answer = |value: &str| json!({"result": {"type": "string", "value": value}});

        assert_eq!(selected(&answer("abc")), Some("abc".to_owned()));
        assert_eq!(selected(&answer("")), None);
    }

    #[test]
    fn only_the_top_frame_sets_the_address() {
        let top = json!({"frame": {"id": "a", "url": "https://x.test/"}});
        let inner = json!({"frame": {"id": "b", "parentId": "a", "url": "https://ad.test/"}});

        assert_eq!(top_frame_url(&top), Some("https://x.test/"));
        assert_eq!(top_frame_url(&inner), None);
    }

    #[test]
    fn a_move_within_the_main_frames_document_sets_the_address() {
        let moved = json!({"frameId": "a", "url": "https://x.test/two"});

        assert_eq!(moved_url(&moved, Some("a")), Some("https://x.test/two"));
        assert_eq!(moved_url(&moved, Some("b")), None);
        assert_eq!(moved_url(&moved, None), None);
    }

    /// Reads until `done`; gives up after five messages.
    fn pump_until(bridge: &mut Bridge, done: fn(&Drive) -> bool) {
        for _ in 0..5 {
            if done(bridge.drive()) {
                break;
            }
            bridge.pump(0, 5_000).unwrap();
        }
    }

    #[test]
    fn a_holder_that_cannot_stop_never_locks() {
        let old = json!({"driving": true, "targetId": "two"});

        assert_eq!(Drive::of(&old).driving, false);
    }

    #[test]
    fn a_held_browser_shows_the_page_the_agent_acts_on() {
        use crate::Emulation;
        use ob_gui_api::Pane as _;
        use std::io::{Read as _, Write as _};

        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("app@ws1.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let mut bridge = Bridge::connect(&path, ScreencastConfig::default()).unwrap();
        let (mut holder, _) = listener.accept().unwrap();
        holder
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let page = |session: &str, target: &str| {
            json!({"method": "Target.attachedToTarget", "params": {"sessionId": session,
                "targetInfo": {"type": "page", "targetId": target, "url": format!("http://{target}.test/")}}})
        };

        for message in [
            json!({"method": "Overbridge.hello", "params": {"pid": 7, "driving": false}}),
            page("S1", "one"),
            page("S2", "two"),
            json!({"method": "Overbridge.driving", "params": {"driving": true, "stopped": false, "targetId": "two"}}),
        ] {
            holder.write_all(format!("{message}\0").as_bytes()).unwrap();
        }
        pump_until(&mut bridge, |drive| drive.driving);
        let locked = bridge.pane().locked();
        let stopped = json!({"method": "Overbridge.driving", "params": {"driving": false, "stopped": true,
            "steps": [{"what": "Click", "ms": 800}, {"what": "Type", "ms": null}], "count": 2}});
        holder.write_all(format!("{stopped}\0").as_bytes()).unwrap();
        pump_until(&mut bridge, |drive| drive.stopped);
        assert!(locked);
        assert_eq!(
            *bridge.drive(),
            Drive {
                driving: false,
                stopped: true,
                steps: vec![
                    Step {
                        what: "Click".to_owned(),
                        took_ms: Some(800),
                    },
                    Step {
                        what: "Type".to_owned(),
                        took_ms: None,
                    },
                ],
                count: 2,
            }
        );
        bridge.pane().reload();
        bridge.pane().emulate(Some(Emulation::new(600, 700, false)));
        bridge.pump(0, 0).unwrap();
        let mut sent = Vec::new();
        let mut buffer = [0_u8; 4096];
        while !String::from_utf8_lossy(&sent).contains("Page.reload") {
            let read = holder.read(&mut buffer).unwrap();
            assert!(read > 0);
            sent.extend_from_slice(&buffer[..read]);
        }
        let reload = String::from_utf8_lossy(&sent)
            .split('\0')
            .find(|frame| frame.contains("Page.reload"))
            .map(str::to_owned)
            .unwrap();

        assert!(reload.contains(r#""sessionId":"S2""#), "{reload}");
        assert_eq!(bridge.pid(), Some(7));
        assert_eq!(bridge.pane().view().address, "http://two.test/");
    }

    #[test]
    fn a_pumped_stub_browser_delivers_its_frame_to_the_view() {
        use ob_gui_api::Pane as _;

        // the stand-in answers Page.enable, then sends one frame event and waits to be ended
        let script = "head -c1 <&3 >/dev/null; printf '{\"id\":1}\\0{\"method\":\"Target.attachedToTarget\",\"params\":{\"sessionId\":\"S\",\"targetInfo\":{\"type\":\"page\"}}}\\0{\"method\":\"Page.screencastFrame\",\"params\":{\"data\":\"/9j/\",\"sessionId\":9,\"metadata\":{\"deviceWidth\":800,\"deviceHeight\":600}}}\\0' >&4; sleep 30";
        let mut bridge = Bridge::start(
            "sh".to_owned(),
            vec![
                "-c".to_owned(),
                script.to_owned(),
                "stub".to_owned(),
                "--remote-debugging-pipe".to_owned(),
            ],
            Vec::new(),
            ScreencastConfig::default(),
        )
        .unwrap();

        bridge.pane().shown(true);
        bridge.pane().focus_changed(true);

        // the answer to setAutoAttach, the attach event and the frame arrive in order; give up after five messages
        let mut frames = 0;

        for _ in 0..5 {
            frames = bridge.pump(0, 5_000).unwrap().frames.saturating_add(frames);

            if frames > 0 {
                break;
            }
        }

        assert_eq!(frames, 1);
        assert_eq!(
            bridge.pane().view().frame.as_deref(),
            Some(&[0xff, 0xd8, 0xff][..])
        );
    }
}
