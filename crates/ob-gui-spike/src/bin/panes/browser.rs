//! Browser pane: headless Chromium driven over CDP, Page.startScreencast frames shown as a GPUI image,
//! mouse, wheel and keys forwarded with Input.dispatch*.
use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use base64::Engine;
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{
    Context, FocusHandle, Focusable, ImageSource, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseUpEvent,
    ParentElement, Render, RenderImage, ScrollWheelEvent, Styled, Window, div, img, prelude::*, px, rgb,
};
use serde_json::{Value, json};
use smallvec::smallvec;

pub const VIEW: (u32, u32) = (1200, 700);

pub struct BrowserPane {
    image: Option<Arc<RenderImage>>,
    out: Sender<Value>,
    child: Child,
    focus: FocusHandle,
    url: String,
    editing_url: bool,
    pending: Option<Instant>,
    frames: u64,
    first: Option<Instant>,
    started: Instant,
    origin: (f32, f32),
}

impl Drop for BrowserPane {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

fn http_get(port: u16, path: &str) -> Option<String> {
    let mut stream = TcpStream::connect(("localhost", port)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    write!(stream, "GET {path} HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n").ok()?;
    let mut bytes = Vec::new();
    let mut chunk = [0_u8; 4096];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                bytes.extend_from_slice(chunk.get(..n)?);
                let text = String::from_utf8_lossy(&bytes);
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let want = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok()));
                    if want.is_some_and(|w| body.len() >= w) {
                        break;
                    }
                }
            }
        }
    }
    String::from_utf8_lossy(&bytes).split_once("\r\n\r\n").map(|(_, body)| body.to_owned())
}

fn worker(port: u16, rx: Receiver<Value>, frames: UnboundedSender<Arc<RenderImage>>) {
    let ws_url = loop {
        let got = http_get(port, "/json/list");
        if let Some(body) = got {
            if let Ok(Value::Array(list)) = serde_json::from_str::<Value>(&body) {
                if let Some(url) = list.iter().find(|t| t["type"] == "page").and_then(|t| t["webSocketDebuggerUrl"].as_str()) {
                    break url.to_owned();
                }
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let ws_url = format!("ws://127.0.0.1:{port}{}", ws_url.split_once("/devtools").map_or(String::new(), |(_, rest)| format!("/devtools{rest}")));
    eprintln!("cdp_ws_url={ws_url}");
    let (mut socket, _) = match tungstenite::connect(ws_url) { Ok(ok) => ok, Err(err) => { eprintln!("cdp_connect_err={err}"); return } };
    eprintln!("cdp_connected");
    if let tungstenite::stream::MaybeTlsStream::Plain(stream) = socket.get_mut() {
        let _ = stream.set_read_timeout(Some(Duration::from_millis(4)));
    }
    let mut id = 0_u64;
    let mut send = |socket: &mut tungstenite::WebSocket<_>, method: &str, params: Value| {
        id += 1;
        let _ = socket.send(tungstenite::Message::text(json!({"id": id, "method": method, "params": params}).to_string()));
    };
    send(&mut socket, "Page.enable", json!({}));
    send(&mut socket, "Emulation.setDeviceMetricsOverride", json!({"width": VIEW.0, "height": VIEW.1, "deviceScaleFactor": 1, "mobile": false}));
    send(&mut socket, "Page.startScreencast", json!({"format": "jpeg", "quality": 70, "maxWidth": VIEW.0, "maxHeight": VIEW.1, "everyNthFrame": 1}));
    loop {
        while let Ok(cmd) = rx.try_recv() {
            let method = cmd["method"].as_str().unwrap_or_default().to_owned();
            send(&mut socket, &method, cmd["params"].clone());
        }
        match socket.read() {
            Ok(tungstenite::Message::Text(text)) => {
                let Ok(msg) = serde_json::from_str::<Value>(&text) else { continue };
                if msg["method"] == "Page.screencastFrame" {
                    let session = msg["params"]["sessionId"].clone();
                    send(&mut socket, "Page.screencastFrameAck", json!({"sessionId": session}));
                    let Some(data) = msg["params"]["data"].as_str() else { continue };
                    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data) else { continue };
                    let decoded = match image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg) { Ok(d) => d, Err(err) => { eprintln!("jpeg_err={err}"); continue } };
                    let mut rgba = decoded.to_rgba8();
                    for px in rgba.pixels_mut() {
                        px.0.swap(0, 2);
                    }
                    let render = RenderImage::new(smallvec![image::Frame::new(rgba)]);
                    if frames.unbounded_send(Arc::new(render)).is_err() {
                        return;
                    }
                }
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(err)) if matches!(err.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(err) => { eprintln!("cdp_read_err={err}"); return }
        }
    }
}

impl BrowserPane {
    pub fn new(cx: &mut Context<Self>, url: &str, port: u16, profile: &str) -> Self {
        let child = Command::new("chromium")
            .env("TMPDIR", "/tmp")
            .args([
                "--headless=new",
                &format!("--remote-debugging-port={port}"),
                &format!("--user-data-dir={profile}"),
                "--no-first-run",
                "--no-default-browser-check",
                &format!("--window-size={},{}", VIEW.0, VIEW.1),
                "about:blank",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("chromium");
        let (out, rx) = channel();
        let (ftx, mut frx) = unbounded();
        std::thread::spawn(move || worker(port, rx, ftx));
        let _ = out.send(json!({"method": "Page.navigate", "params": {"url": url}}));
        cx.spawn(async move |this, cx| {
            while let Some(image) = frx.next().await {
                let _ = this.update(cx, |pane, cx| {
                    pane.frames += 1;
                    if pane.frames % 50 == 0 { pane.report(); }
                    pane.first.get_or_insert_with(Instant::now);
                    if let Some(started) = pane.pending.take() {
                        eprintln!("input_to_frame_ms={:.1}", started.elapsed().as_secs_f64() * 1000.0);
                    }
                    pane.image = Some(image);
                    cx.notify();
                });
            }
        })
        .detach();
        Self {
            image: None, out, child, focus: cx.focus_handle(), url: url.to_owned(), editing_url: false, pending: None,
            frames: 0, first: None, started: Instant::now(), origin: (0.0, 64.0),
        }
    }

    pub fn report(&self) {
        let secs = self.first.map_or(0.0, |f| f.elapsed().as_secs_f64());
        eprintln!("browser_frames={} fps={:.1} since_start_s={:.1}", self.frames, self.frames as f64 / secs.max(0.001), self.started.elapsed().as_secs_f64());
    }

    pub fn click(&mut self, x: f32, y: f32) {
        self.mouse("mousePressed", x, y);
        self.mouse("mouseReleased", x, y);
    }

    fn mouse(&mut self, kind: &str, x: f32, y: f32) {
        self.pending = Some(Instant::now());
        let _ = self.out.send(json!({"method": "Input.dispatchMouseEvent", "params": {"type": kind, "x": x, "y": y, "button": "left", "clickCount": 1}}));
    }

    fn on_down(&mut self, e: &MouseDownEvent, _w: &mut Window, _cx: &mut Context<Self>) {
        self.mouse("mousePressed", f32::from(e.position.x) - self.origin.0, f32::from(e.position.y) - self.origin.1);
    }

    fn on_up(&mut self, e: &MouseUpEvent, _w: &mut Window, _cx: &mut Context<Self>) {
        self.mouse("mouseReleased", f32::from(e.position.x) - self.origin.0, f32::from(e.position.y) - self.origin.1);
    }

    fn on_wheel(&mut self, e: &ScrollWheelEvent, _w: &mut Window, _cx: &mut Context<Self>) {
        let delta = e.delta.pixel_delta(px(20.0));
        let _ = self.out.send(json!({"method": "Input.dispatchMouseEvent", "params": {"type": "mouseWheel", "x": f32::from(e.position.x) - self.origin.0, "y": f32::from(e.position.y) - self.origin.1, "deltaX": -f32::from(delta.x), "deltaY": -f32::from(delta.y)}}));
    }

    fn on_key(&mut self, e: &KeyDownEvent, _w: &mut Window, cx: &mut Context<Self>) {
        let key = &e.keystroke;
        if key.modifiers.control && key.key == "l" {
            self.editing_url = true;
            self.url.clear();
            cx.notify();
            return;
        }
        if self.editing_url {
            match key.key.as_str() {
                "enter" => {
                    self.editing_url = false;
                    let url = if self.url.contains("://") { self.url.clone() } else { format!("https://{}", self.url) };
                    let _ = self.out.send(json!({"method": "Page.navigate", "params": {"url": url}}));
                }
                "backspace" => {
                    self.url.pop();
                }
                _ => {
                    if let Some(text) = &key.key_char {
                        self.url.push_str(text);
                    }
                }
            }
            cx.notify();
            return;
        }
        self.pending = Some(Instant::now());
        let named = match key.key.as_str() {
            "enter" => Some(("Enter", 13)),
            "backspace" => Some(("Backspace", 8)),
            "tab" => Some(("Tab", 9)),
            "escape" => Some(("Escape", 27)),
            "up" => Some(("ArrowUp", 38)),
            "down" => Some(("ArrowDown", 40)),
            "left" => Some(("ArrowLeft", 37)),
            "right" => Some(("ArrowRight", 39)),
            _ => None,
        };
        let params = match (named, &key.key_char) {
            (Some((name, code)), _) => json!({"type": "rawKeyDown", "key": name, "windowsVirtualKeyCode": code}),
            (None, Some(text)) => json!({"type": "char", "text": text, "key": text}),
            _ => return,
        };
        let _ = self.out.send(json!({"method": "Input.dispatchKeyEvent", "params": params}));
    }
}

impl Focusable for BrowserPane {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for BrowserPane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bar = div().h(px(32.0)).w_full().bg(rgb(0x313244)).text_color(rgb(0xcdd6f4)).px_2().child(format!(
            "{}{}",
            if self.editing_url { "url> " } else { "" },
            self.url
        ));
        let page = match &self.image {
            Some(image) => div().child(img(ImageSource::Render(image.clone())).w(px(VIEW.0 as f32)).h(px(VIEW.1 as f32))),
            None => div().text_color(rgb(0x6c7086)).child("starting chromium..."),
        };
        div()
            .id("browser")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_up))
            .on_scroll_wheel(cx.listener(Self::on_wheel))
            .size_full()
            .bg(rgb(0x1e1e2e))
            .child(bar)
            .child(page)
    }
}
