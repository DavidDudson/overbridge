//! `item close <id> (--done | --partial) [--gap text | --gap-file f|-]` (`src/item-close.ts`): close an item, or comment that it
//! is partly done, and file what was left undone under the same parent.
//!
//! Steps run in order, the gap first and then the comment or the close, and each skips itself when its effect is already
//! there: a gap item carrying the marker, a finished item, an identical comment. A step that fails prints the step, the
//! steps already done and the command to run again as JSON, and exits 1.

use serde_json::Value;

use super::pm::{self, NewItem, Provider, WorkItem};
use super::{Parsed, Reach, Refusal, body_text};
use crate::{Exit, Io};

/// How long a gap item's title is, at most.
const TITLE_MAX: usize = 80;

/// How much of a long first line a gap title keeps before its `...`.
const TITLE_KEPT: usize = 77;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Done,
    Partial,
}

impl Mode {
    const fn flag(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Partial => "partial",
        }
    }
}

/// Which of `--done` and `--partial` were given.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Closing {
    #[default]
    Neither,
    Done,
    Partial,
    Both,
}

impl Closing {
    pub(super) const fn with_done(self) -> Self {
        match self {
            Self::Neither | Self::Done => Self::Done,
            Self::Partial | Self::Both => Self::Both,
        }
    }

    pub(super) const fn with_partial(self) -> Self {
        match self {
            Self::Neither | Self::Partial => Self::Partial,
            Self::Done | Self::Both => Self::Both,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Gap,
    Comment,
    Close,
}

impl Step {
    const fn name(self) -> &'static str {
        match self {
            Self::Gap => "gap",
            Self::Comment => "comment",
            Self::Close => "close",
        }
    }
}

/// What a close was asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Request {
    id: String,
    mode: Mode,
    /// What was left undone; filed as an item under the same parent.
    gap: Option<String>,
    /// The gap came from stdin, so the command to run again reads stdin too.
    via_stdin: bool,
}

/// The line a gap item carries so a rerun finds it instead of filing it again. The id is normalised and the marker closed
/// with a bracket, so item 12's marker is not found inside item 123's gap.
pub(super) fn gap_marker(id: &str) -> String {
    format!(
        "[overbridge-gap-of: {}]",
        id.strip_prefix('#').unwrap_or(id).to_uppercase()
    )
}

/// A gap item's title: the first line of the gap, cut at 80 characters.
pub(super) fn gap_title(gap: &str) -> String {
    let first = gap
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default()
        .trim_start_matches('#')
        .trim();

    if first.chars().count() > TITLE_MAX {
        let kept: String = first.chars().take(TITLE_KEPT).collect();

        format!("{}...", kept.trim_end())
    } else {
        first.to_owned()
    }
}

fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// The command that reruns the request: every step is idempotent, so it is the same command.
fn rerun_command(request: &Request) -> String {
    let gap = match &request.gap {
        None => String::new(),
        Some(_) if request.via_stdin => " --gap-file -".to_owned(),
        Some(text) => format!(" --gap {}", shell_quote(text)),
    };

    format!(
        "overbridge item close {} --{}{gap}",
        request.id,
        request.mode.flag()
    )
}

fn json_text(text: &str) -> String {
    Value::from(text).to_string()
}

/// A step that failed, as the JSON to print.
fn stopped(request: &Request, step: Step, done: &[Step], error: &Refusal) -> String {
    let finished: Vec<String> = done.iter().map(|each| json_text(each.name())).collect();

    format!(
        "{{\"ok\":false,\"step\":{},\"done\":[{}],\"error\":{},\"next\":{}}}",
        json_text(step.name()),
        finished.join(","),
        json_text(&error.0),
        json_text(&rerun_command(request)),
    )
}

/// File the gap, or find the item an earlier run filed; whether it already existed comes with it.
fn file_gap(
    provider: &Provider<'_>,
    id: &str,
    text: &str,
    url: &str,
) -> Result<(WorkItem, bool), Refusal> {
    let marker = gap_marker(id);

    if let Some(found) = pm::find_by_body(provider, &marker)? {
        return Ok((found, true));
    }
    let parent = pm::parent_of(provider, id)?;
    let filed = NewItem {
        title: gap_title(text),
        body: format!("{text}\n\nFollow-up to {url}.\n\n{marker}"),
        labels: Vec::new(),
        parent,
    };

    Ok((provider.create_item(&filed)?, false))
}

/// Close the item unless it is closed already; whether this call closed it.
fn finish(provider: &Provider<'_>, id: &str) -> Result<bool, Refusal> {
    if pm::is_done(provider, id)? {
        return Ok(false);
    }
    pm::close_item(provider, id)?;

    Ok(true)
}

/// Run the request: the JSON to print and whether every step went through, or a failure before anything changed.
fn execute(provider: &Provider<'_>, request: &Request) -> Result<(String, bool), Refusal> {
    // a provider with no link (jira without a url) is a config error before anything has changed
    let url = provider.link(&request.id)?;
    let mut done = Vec::new();
    let mut gap = None;

    if let Some(text) = request
        .gap
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        match file_gap(provider, &request.id, text, &url) {
            Ok(filed) => gap = Some(filed),
            Err(why) => return Ok((stopped(request, Step::Gap, &done, &why), false)),
        }
        done.push(Step::Gap);
    }
    let (step, worked) = match request.mode {
        Mode::Partial => (
            Step::Comment,
            pm::comment_item(
                provider,
                &request.id,
                &gap.as_ref().map_or_else(
                    || "Partly done.".to_owned(),
                    |(item, _)| format!("Partly done. The rest: {}", item.url),
                ),
            ),
        ),
        Mode::Done => (Step::Close, finish(provider, &request.id)),
    };
    let changed = match worked {
        Ok(changed) => changed,
        Err(why) => return Ok((stopped(request, step, &done, &why), false)),
    };
    let printed = format!(
        "{{\"ok\":true,\"id\":{},\"url\":{},\"closed\":{},\"commented\":{}",
        json_text(&request.id),
        json_text(&url),
        changed && request.mode == Mode::Done,
        changed && request.mode == Mode::Partial,
    );
    let filed = gap.map_or_else(String::new, |(item, existed)| {
        format!(
            ",\"gap\":{{\"id\":{},\"url\":{},\"existed\":{existed}}}",
            json_text(&item.id),
            json_text(&item.url),
        )
    });

    Ok((format!("{printed}{filed}}}"), true))
}

/// The request the flags and the item id ask for, or the message that says why they do not.
fn request_of(id: &str, parsed: &Parsed, reach: &Reach<'_>) -> Result<Request, Refusal> {
    let mode = match parsed.closing {
        Closing::Done => Mode::Done,
        Closing::Partial => Mode::Partial,
        Closing::Neither | Closing::Both => {
            return Err(Refusal(
                "overbridge item close: pass exactly one of --done or --partial".to_owned(),
            ));
        }
    };

    if parsed.gap.is_some() && parsed.gap_file.is_some() {
        return Err(Refusal(
            "overbridge item close: pass --gap or --gap-file, not both".to_owned(),
        ));
    }
    let gap = match (&parsed.gap, &parsed.gap_file) {
        (Some(text), _) => Some(text.clone()),
        (None, Some(file)) => Some(body_text(reach, file)?),
        (None, None) => None,
    };

    if gap.as_deref().is_some_and(|text| text.trim().is_empty()) {
        return Err(Refusal(
            "overbridge item close: the gap is empty. Leave --gap out to file none".to_owned(),
        ));
    }

    Ok(Request {
        id: id.to_owned(),
        mode,
        gap,
        via_stdin: parsed.gap_file.as_deref() == Some("-"),
    })
}

/// `item close`: prints the result as JSON on stdout, exit 1 when a step stopped.
pub(super) fn run(
    provider: &Provider<'_>,
    parsed: &Parsed,
    reach: &Reach<'_>,
    io: &mut Io<'_>,
) -> Exit {
    let outcome = parsed
        .positionals
        .first()
        .ok_or_else(|| Refusal("overbridge item close: an item id is required".to_owned()))
        .and_then(|id| request_of(id, parsed, reach))
        .and_then(|request| execute(provider, &request));

    match outcome {
        Ok((text, whole)) => {
            writeln!(io.out, "{text}").unwrap_or_default();

            Exit::Code(i32::from(!whole))
        }
        Err(why) => super::refuse(io, &why.0),
    }
}
