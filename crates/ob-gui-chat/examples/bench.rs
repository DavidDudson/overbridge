//! `cargo run --release -p ob-gui-chat --example bench`. The budget is the 16.7 ms frame the panes draw in; the pane must add a small part of it.

use std::io::Write as _;
use std::time::Instant;

use ob_gui_api::{Key, Modifiers, Pane as _, Size};
use ob_gui_chat::{ChatEvent, ChatPane, ChatSection, Transcript};

const RUNS: usize = 50;
const TURNS: usize = 700;
const FRAME_BUDGET_MS: f64 = 16.7;
const ANSWER: &str = "## Plan\n\nThe **pane** keeps `state` apart from drawing, see [docs](https://example.test/docs).\n\n- first item that is long enough to wrap at the width of a narrow window\n- second item\n\n```rust\nlet answer = 42;\n```\n\n> a quoted remark\n";

fn feed(pane: &mut ChatPane, turn: usize) {
    let output = (0..30)
        .map(|line| format!("output line {line}"))
        .collect::<Vec<_>>()
        .join("\n");
    for event in [
        ChatEvent::User {
            text: format!(
                "question {turn} with enough words to wrap in a window of eighty columns, more or less"
            ),
        },
        ChatEvent::Thinking {
            id: format!("t{turn}"),
            text: "weighing the options".to_owned(),
        },
        ChatEvent::ToolStart {
            id: format!("c{turn}"),
            parent: None,
            name: "Bash".to_owned(),
            input: "cargo test".to_owned(),
            reason: String::new(),
        },
        ChatEvent::ToolEnd {
            id: format!("c{turn}"),
            output,
            failed: false,
        },
        ChatEvent::Assistant {
            id: format!("a{turn}"),
            text: ANSWER.to_owned(),
        },
    ] {
        pane.push(event);
    }
}

/// Five long answers as the live stream reports them, a word a delta.
fn deltas() -> Vec<ChatEvent> {
    (0..20_000_usize)
        .map(|word| ChatEvent::Assistant {
            id: format!("m{}", word / 4000),
            text: "word ".to_owned(),
        })
        .collect()
}

fn p50(mut run: impl FnMut()) -> f64 {
    let mut times: Vec<f64> = (0..RUNS)
        .map(|_run| {
            let start = Instant::now();
            run();
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);

    times.get(RUNS / 2).copied().unwrap_or_default()
}

fn main() -> Result<(), std::io::Error> {
    let mut pane = ChatPane::new(
        &ChatSection::default(),
        Size {
            width: 100,
            height: 50,
        },
    );
    let mut out = std::io::stdout();
    let start = Instant::now();
    for turn in 0..TURNS {
        feed(&mut pane, turn);
    }
    let cold = {
        std::hint::black_box(pane.view());
        start.elapsed().as_secs_f64() * 1000.0
    };
    writeln!(
        out,
        "cold      {TURNS} turns pushed and drawn once {cold:.3} ms"
    )?;

    let idle = p50(|| {
        std::hint::black_box(pane.view());
    });
    writeln!(out, "idle      view p50 {idle:.3} ms")?;

    let mut delta = 0_usize;
    let streaming = p50(|| {
        delta = delta.saturating_add(1);
        pane.push(ChatEvent::Assistant {
            id: "live".to_owned(),
            text: format!("word{delta} "),
        });
        std::hint::black_box(pane.view());
    });
    writeln!(out, "streaming push and view p50 {streaming:.3} ms")?;

    let body = serde_json::to_string(&deltas())?;
    let reread = p50(|| {
        let mut transcript = Transcript::new();
        for event in serde_json::from_str::<Vec<ChatEvent>>(&body).unwrap_or_default() {
            transcript.apply(event);
        }
        std::hint::black_box(transcript);
    });
    writeln!(
        out,
        "reread    20000 deltas parsed and applied p50 {reread:.3} ms"
    )?;

    pane.key(&Key {
        name: "g".to_owned(),
        modifiers: Modifiers::NONE,
    });
    let scrolled = p50(|| {
        pane.scroll(7);
        std::hint::black_box(pane.view());
    });
    writeln!(out, "scrolled  scroll and view p50 {scrolled:.3} ms")?;

    let worst = idle.max(streaming).max(scrolled);
    if worst > FRAME_BUDGET_MS {
        return Err(std::io::Error::other("over the frame budget"));
    }

    Ok(())
}
