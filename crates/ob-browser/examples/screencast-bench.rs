//! Cost of the screencast: `cargo run --release -p ob-browser --example screencast-bench` (needs `chromium` on PATH).
//!
//! For an idle, a scrolling and an animated page it starts headless Chromium with a temporary profile, shows and
//! focuses the pane, pumps its frames for ten seconds after two of settling and prints one line per page: frames per
//! second, CPU of Chromium's whole process tree and of this process (the pump and the base64 decode, not the JPEG
//! decode, which belongs to the toolkit), and the tree's PSS. CPU is in percent of one core.

use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::time::{Duration, Instant};

use ob_browser::{Bridge, Cdp, Launch, ScreencastConfig, args};
use ob_gui_api::{Key, Modifiers, Pane as _, Size};

const SETTLE: Duration = Duration::from_secs(2);
const WINDOW: Duration = Duration::from_secs(10);
const TICKS_PER_SECOND: f64 = 100.0;
const PUMP_WAIT_MS: u64 = 16;
/// While the user "works" a key reaches the page this often, which holds the stream at its active rate.
const KEY_EVERY_MS: u64 = 500;

const IDLE: &str = "<body style='background:#223'><h1>idle</h1></body>";
const SCROLL: &str = "<body style='margin:0'><div style='height:200000px;background:linear-gradient(red,blue)'></div><script>setInterval(()=>scrollBy(0,40),16)</script></body>";
const ANIMATED: &str = "<style>@keyframes m{from{left:0}to{left:80vw}}div{position:absolute;width:80px;height:80px;background:orange;animation:m 2s linear infinite alternate}</style><div></div>";

fn data_url(html: &str) -> String {
    let mut url = String::from("data:text/html,");

    for byte in html.bytes() {
        if byte.is_ascii_alphanumeric() {
            url.push(char::from(byte));
        } else {
            write!(url, "%{byte:02X}").unwrap_or_default();
        }
    }

    url
}

/// utime plus stime of a process, in clock ticks.
fn ticks(stat: &str) -> Option<u64> {
    let after = stat.get(stat.rfind(')')?.checked_add(2)?..)?;
    let mut fields = after.split(' ').skip(11);
    let user: u64 = fields.next()?.parse().ok()?;
    let system: u64 = fields.next()?.parse().ok()?;

    Some(user.saturating_add(system))
}

fn pss_kb(pid: &str) -> u64 {
    fs::read_to_string(format!("/proc/{pid}/smaps_rollup"))
        .ok()
        .and_then(|text| {
            text.lines()
                .find_map(|line| line.strip_prefix("Pss:"))
                .and_then(|rest| rest.trim().trim_end_matches("kB").trim().parse().ok())
        })
        .unwrap_or(0)
}

/// Total CPU ticks and PSS (kB) of every process whose command line names `profile`.
fn tree(profile: &Path) -> (u64, u64) {
    let needle = profile.display().to_string();
    let mut total = (0_u64, 0_u64);

    for entry in fs::read_dir("/proc").into_iter().flatten().flatten() {
        let pid = entry.file_name().to_string_lossy().into_owned();
        let named = fs::read(format!("/proc/{pid}/cmdline"))
            .is_ok_and(|bytes| String::from_utf8_lossy(&bytes).contains(&needle));

        if named
            && let Some(cpu) = fs::read_to_string(format!("/proc/{pid}/stat"))
                .ok()
                .as_deref()
                .and_then(ticks)
        {
            total = (
                total.0.saturating_add(cpu),
                total.1.saturating_add(pss_kb(&pid)),
            );
        }
    }

    total
}

fn own_ticks() -> u64 {
    fs::read_to_string("/proc/self/stat")
        .ok()
        .as_deref()
        .and_then(ticks)
        .unwrap_or(0)
}

fn percent(ticks: u64, seconds: f64) -> f64 {
    f64::from(u32::try_from(ticks).unwrap_or(u32::MAX)) / TICKS_PER_SECOND / seconds * 100.0
}

fn run(name: &str, html: &str, working: bool) -> Result<String, Box<dyn std::error::Error>> {
    let profile = std::env::temp_dir().join(format!("ob-screencast-bench-{name}-{working}"));
    let url = data_url(html);
    let browser_args = args(&Launch {
        url: &url,
        profile_dir: &profile,
        class: "ob-screencast-bench",
        headless: true,
        cdp: Cdp::Pipe,
    });
    let mut bridge = Bridge::start(
        "chromium".to_owned(),
        browser_args,
        Vec::new(),
        ScreencastConfig::default(),
    )?;
    let started = Instant::now();
    let (mut browser_start, mut own_start) = (0, 0);
    let mut measuring = false;
    let mut frames = 0_usize;
    let mut next_key_ms = 0_u64;

    bridge.pane().resized(Size {
        width: 1280,
        height: 720,
    });
    bridge.pane().shown(true);
    bridge.pane().focus_changed(true);

    while started.elapsed() < SETTLE.saturating_add(WINDOW) {
        let now_ms = u64::try_from(started.elapsed().as_millis())?;
        let pumped = bridge.pump(now_ms, PUMP_WAIT_MS)?;

        if working && now_ms >= next_key_ms {
            next_key_ms = now_ms.saturating_add(KEY_EVERY_MS);
            bridge.pane().key(&Key {
                name: "a".to_owned(),
                modifiers: Modifiers::NONE,
            });
        }

        if started.elapsed() >= SETTLE {
            if !measuring {
                measuring = true;
                browser_start = tree(&profile).0;
                own_start = own_ticks();
            }
            frames = frames.saturating_add(pumped.frames);
        }
    }

    let (browser_end, pss) = tree(&profile);
    let seconds = WINDOW.as_secs_f64();
    let mode = if working { "working" } else { "resting" };
    let line = format!(
        "{name:9} {mode:7} {:5.1} fps  browser {:5.1} %  pump {:4.1} %  PSS {:4} MB",
        f64::from(u32::try_from(frames)?) / seconds,
        percent(browser_end.saturating_sub(browser_start), seconds),
        percent(own_ticks().saturating_sub(own_start), seconds),
        pss / 1024,
    );

    drop(bridge);
    fs::remove_dir_all(&profile).unwrap_or_default();

    Ok(line)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut out = std::io::stdout();

    for (name, html) in [
        ("idle", IDLE),
        ("scrolling", SCROLL),
        ("animated", ANIMATED),
    ] {
        for working in [true, false] {
            writeln!(out, "{}", run(name, html, working)?)?;
        }
    }

    Ok(())
}
