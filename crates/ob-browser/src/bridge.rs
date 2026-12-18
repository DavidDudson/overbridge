//! The browser pane wired to a live CDP session: Chromium's events become the pane's frames, its requests go out.
//!
//! [`Bridge::pump` ](Bridge::pump) is the one call the GUI's tick makes. It never blocks: it steps the pane's clock,
//! files what the browser sent (`Page.screencastFrame`, `Page.frameNavigated`) and writes what the pane queued.

use std::sync::Arc;

use ob_gui_api::Size;
use serde_json::{Value, json};

use crate::cdp::Message;
use crate::pane::{BrowserPane, Frame};
use crate::screencast::ScreencastConfig;
use crate::session::{CdpSession, SessionError};

/// What one pump found.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pumped {
    /// A frame arrived, so the view has something new to draw.
    pub frames: usize,
}

/// A browser and the pane that shows it.
#[derive(Debug)]
pub struct Bridge {
    session: CdpSession,
    pane: BrowserPane,
    /// The page's flat session id once the browser has attached it; the pane's requests wait for it.
    page: Option<String>,
}

impl Bridge {
    /// Starts the browser and turns its page events on.
    ///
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
        })
    }

    pub const fn pane(&mut self) -> &mut BrowserPane {
        &mut self.pane
    }

    /// Steps the pane to `now_ms`, takes in what the browser sent and sends what the pane wants sent. It waits up to
    /// `wait_ms` for the first message and no longer for the rest, so the GUI's tick passes 0.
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
                self.session
                    .send_in(Some(page), request.method, &request.params)?;
            }
        }

        Ok(pumped)
    }

    /// Keeps the first page that attaches and turns its page events on.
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
        }
    }

    fn take(&mut self, message: Message, pumped: &mut Pumped) {
        let Message::Event { method, params } = message else {
            return;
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
        }
    }
}

/// The address of a navigation of the page itself; a frame inside it has a parent and is not the address bar's.
fn top_frame_url(params: &Value) -> Option<&str> {
    let frame = params.get("frame")?;

    if frame.get("parentId").is_some() {
        return None;
    }

    frame.get("url")?.as_str()
}

/// A `Page.screencastFrame` as the pane's [`Frame`]; `None` when its data or ids are unusable.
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

/// A size Chromium sent as an integer or a float, rounded.
fn pixels(value: &Value) -> Option<u32> {
    value.as_u64().map_or_else(
        || format!("{:.0}", value.as_f64()?).parse().ok(),
        |whole| u32::try_from(whole).ok(),
    )
}

/// Standard base64 with or without padding; `None` on any other byte or an impossible length.
fn base64_decode(text: &str) -> Option<Vec<u8>> {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let sextets = text
        .bytes()
        .take_while(|byte| *byte != b'=')
        .map(|byte| {
            ALPHABET
                .iter()
                .position(|letter| *letter == byte)
                .and_then(|value| u32::try_from(value).ok())
        })
        .collect::<Option<Vec<u32>>>()?;
    let mut out = Vec::new();

    for group in sextets.chunks(4) {
        let packed = (0..4).fold(0_u32, |acc, at| {
            acc.saturating_mul(64)
                .saturating_add(group.get(at).copied().unwrap_or(0))
        });
        let bytes = packed.to_be_bytes();
        let count = match group.len() {
            4 => 3,
            3 => 2,
            2 => 1,
            _ => return None,
        };

        out.extend_from_slice(bytes.get(1..)?.get(..count)?);
    }

    Some(out)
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
    fn only_the_top_frame_sets_the_address() {
        let top = json!({"frame": {"id": "a", "url": "https://x.test/"}});
        let inner = json!({"frame": {"id": "b", "parentId": "a", "url": "https://ad.test/"}});

        assert_eq!(top_frame_url(&top), Some("https://x.test/"));
        assert_eq!(top_frame_url(&inner), None);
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
