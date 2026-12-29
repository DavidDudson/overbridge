//! The browser pane wired to a live CDP session.
//!
//! [`Bridge::pump`](Bridge::pump) is the one call the GUI's tick makes, and it never blocks.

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

#[derive(Debug)]
pub struct Bridge {
    session: CdpSession,
    pane: BrowserPane,
    /// Set once the browser attaches the page; the pane's requests wait for it.
    page: Option<String>,
    /// The page's main frame, whose id is the target's.
    frame: Option<String>,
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
        let mut session = CdpSession::start(program, args, env)?;

        // the pipe is the browser's own endpoint: a page answers only inside a session the browser attaches
        session.send(
            "Target.setAutoAttach",
            &json!({"autoAttach": true, "waitForDebuggerOnStart": false, "flatten": true}),
        )?;

        Ok(Self {
            session,
            pane: BrowserPane::new(config),
            page: None,
            frame: None,
            copy: None,
            asking: Vec::new(),
            asked: Vec::new(),
            tokens: 0,
        })
    }

    /// The browser's process group leader.
    #[must_use]
    pub const fn pid(&self) -> u32 {
        self.session.pid()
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

    /// Only the first page that attaches is kept.
    fn attached(&mut self, params: &Value) {
        let is_page = params.pointer("/targetInfo/type").and_then(Value::as_str) == Some("page");

        if let (true, None, Some(session)) = (
            is_page,
            &self.page,
            params.get("sessionId").and_then(Value::as_str),
        ) {
            self.session
                .send_in(Some(session), "Page.enable", &json!({}))
                .unwrap_or_default();
            self.page = Some(session.to_owned());
            self.frame = params
                .pointer("/targetInfo/targetId")
                .and_then(Value::as_str)
                .map(str::to_owned);
        }
    }

    fn take(&mut self, message: Message, pumped: &mut Pumped) {
        let (method, params) = match message {
            Message::Event { method, params } => (method, params),
            Message::Response { id, outcome } => {
                if self.copy == Some(id) {
                    self.copy = None;
                    pumped.copied = outcome.ok().as_ref().and_then(selected);
                } else if let Some(at) = self.asked.iter().position(|(asked, ..)| *asked == id) {
                    let (_, token, query) = self.asked.swap_remove(at);
                    let result = outcome.unwrap_or_default();

                    pumped.answers.push((token, query.answer(&result)));
                }

                return;
            }
        };

        if method == "Target.attachedToTarget" {
            self.attached(&params);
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
