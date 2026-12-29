//! The step file: one step a line, `#` starts a comment line. Coordinates are window pixels from the top left.

#![expect(clippy::min_ident_chars, reason = "the screen axes")]

/// A pointer position in the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Point {
    pub(crate) x: u32,
    pub(crate) y: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Button {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Step {
    Move(Point),
    Click(Button),
    /// Presses the left button where the pointer is, travels and releases.
    Drag(Point),
    /// Wheel notches, positive down.
    Scroll(i32),
    Text(String),
    /// A chord such as `ctrl+shift+p`: modifiers, then an XKB keysym name.
    Key {
        modifiers: Vec<String>,
        key: String,
    },
    Shot(String),
    /// Holds the picture this many milliseconds, so a viewer of a recording can read it.
    Wait(u64),
    /// Waits until the window draws a `state` line containing this text.
    Expect(String),
    /// Moves the stub on, as `POST /fixture/advance/<name>` does.
    Advance(String),
}

const MODIFIERS: [&str; 4] = ["ctrl", "shift", "alt", "logo"];

/// The steps of a script, or the first line that is not one.
pub(crate) fn parse(source: &str) -> Result<Vec<(usize, Step)>, String> {
    source
        .lines()
        .enumerate()
        .map(|(index, line)| (index.saturating_add(1), line.trim_start()))
        .filter(|(_, line)| !line.is_empty() && !line.starts_with('#'))
        .map(|(number, line)| {
            step(line)
                .map(|step| (number, step))
                .ok_or_else(|| format!("line {number} is not a step: {line}"))
        })
        .collect()
}

fn step(line: &str) -> Option<Step> {
    let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
    // the text of `type` and `expect` keeps its spaces
    if verb == "type" {
        return (!rest.is_empty()).then(|| Step::Text(rest.to_owned()));
    }
    if verb == "expect" {
        let want = rest.trim();
        return (!want.is_empty()).then(|| Step::Expect(want.to_owned()));
    }
    let words: Vec<&str> = rest.split_whitespace().collect();
    match (verb, words.as_slice()) {
        ("move", [x, y]) => point(x, y).map(Step::Move),
        ("click", [] | ["left"]) => Some(Step::Click(Button::Left)),
        ("click", ["right"]) => Some(Step::Click(Button::Right)),
        ("click", ["middle"]) => Some(Step::Click(Button::Middle)),
        ("drag", [x, y]) => point(x, y).map(Step::Drag),
        ("scroll", [notches]) => notches.parse().ok().filter(|n| *n != 0).map(Step::Scroll),
        ("key", [chord]) => key(chord),
        ("wait", [millis]) => millis.parse().ok().filter(|n| *n != 0).map(Step::Wait),
        ("shot", [name]) if !name.contains('/') => Some(Step::Shot((*name).to_owned())),
        ("advance", [name]) if !name.contains('/') => Some(Step::Advance((*name).to_owned())),
        _ => None,
    }
}

fn point(x: &str, y: &str) -> Option<Point> {
    Some(Point {
        x: x.parse().ok()?,
        y: y.parse().ok()?,
    })
}

fn key(chord: &str) -> Option<Step> {
    let mut parts: Vec<&str> = chord.split('+').collect();
    let key = parts.pop().filter(|key| !key.is_empty())?;
    parts
        .iter()
        .all(|part| MODIFIERS.contains(part))
        .then(|| Step::Key {
            modifiers: parts.into_iter().map(str::to_owned).collect(),
            key: key.to_owned(),
        })
}

/// The pixels one pointer frame travels.
const STRIDE: u64 = 24;

/// The positions after `from` on the way to `to`, eased at both ends; the last is `to`.
pub(crate) fn path(from: Point, to: Point) -> impl Iterator<Item = Point> {
    let across = u64::from(from.x.abs_diff(to.x));
    let down = u64::from(from.y.abs_diff(to.y));
    let distance = across
        .saturating_mul(across)
        .saturating_add(down.saturating_mul(down))
        .isqrt();
    let frames = distance.div_ceil(STRIDE).max(1);
    (1..=frames).map(move |frame| {
        // smoothstep, 3t² - 2t³ with t = frame / frames, as a fraction of integers
        let part = frame.saturating_mul(frame).saturating_mul(
            frames
                .saturating_mul(3)
                .saturating_sub(frame.saturating_mul(2)),
        );
        let whole = frames.saturating_pow(3);
        Point {
            x: between(from.x, to.x, part, whole),
            y: between(from.y, to.y, part, whole),
        }
    })
}

/// The pixel `part / whole` of the way from `from` to `to`.
fn between(from: u32, to: u32, part: u64, whole: u64) -> u32 {
    let gone = u64::from(from.abs_diff(to))
        .saturating_mul(part)
        .saturating_add(whole / 2)
        .checked_div(whole)
        .and_then(|pixels| u32::try_from(pixels).ok())
        .unwrap_or(0);
    if to < from {
        from.saturating_sub(gone)
    } else {
        from.saturating_add(gone)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn at(x: u32, y: u32) -> Point {
        Point { x, y }
    }

    #[test]
    fn each_line_is_a_step_and_keeps_its_line_number() {
        let source = "# open the palette\nkey ctrl+shift+p\n\ntype  new tab \nmove 10 20\nclick\nclick right\ndrag 30 40\nscroll -3\nshot open\nwait 500\nexpect  term Tests passed \nadvance agent-edit\n";
        let want = vec![
            (
                2,
                Step::Key {
                    modifiers: vec!["ctrl".into(), "shift".into()],
                    key: "p".into(),
                },
            ),
            (4, Step::Text(" new tab ".into())),
            (5, Step::Move(at(10, 20))),
            (6, Step::Click(Button::Left)),
            (7, Step::Click(Button::Right)),
            (8, Step::Drag(at(30, 40))),
            (9, Step::Scroll(-3)),
            (10, Step::Shot("open".into())),
            (11, Step::Wait(500)),
            (12, Step::Expect("term Tests passed".into())),
            (13, Step::Advance("agent-edit".into())),
        ];
        assert_eq!(parse(source), Ok(want));
    }

    #[test]
    fn a_line_that_is_not_a_step_is_refused() {
        let cases = [
            "move 10",
            "move -1 2",
            "click twice",
            "scroll 0",
            "key hyper+k",
            "key ctrl+",
            "shot ../out",
            "type",
            "wait 0",
            "wait 1.5",
            "expect",
            "advance a/b",
        ];
        for line in cases {
            assert_eq!(parse(line), Err(format!("line 1 is not a step: {line}")));
        }
    }

    #[test]
    fn a_move_travels_in_eased_strides_and_ends_on_the_target() {
        let travel: Vec<Point> = path(at(0, 0), at(96, 0)).collect();
        assert_eq!(travel, vec![at(15, 0), at(48, 0), at(81, 0), at(96, 0)]);
        assert_eq!(path(at(5, 5), at(5, 5)).collect::<Vec<_>>(), vec![at(5, 5)]);
    }
}
