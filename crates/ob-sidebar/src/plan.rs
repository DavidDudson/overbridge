//! What a submitted prompt or a kill key asks for (`parseStart`, `killStep` of `src/sidebar.ts`).

use crate::footer::Prompt;

/// Presses of the kill key within this long of the first one confirm it.
const KILL_ARM_MS: f64 = 5_000.0;
/// The key that kills the sidebar's workspace.
const KILL_KEY: &str = "d";
const FALLBACK_REPO: &str = "my-repo";

/// What a submitted new-workspace prompt asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartPlan {
    Run { repo: String, id: String },
    AskRepo { id: String },
    Invalid { message: String },
}

/// What a press of the kill key does.
#[derive(Debug, Clone, PartialEq)]
pub enum KillStep {
    Refuse { message: String },
    Arm { armed_at_ms: f64, message: String },
    Kill,
}

/// What a submitted prompt asks for.
///
/// `<repo> <id>` runs as typed. An id alone uses the one repo the workspace holds (`holds`); with
/// none or several it asks for the repo, keeping the id.
#[must_use]
pub fn parse_start(prompt: &Prompt, holds: &[String]) -> StartPlan {
    let words: Vec<&str> = prompt.text.split_whitespace().collect();
    let example = holds.first().map_or(FALLBACK_REPO, String::as_str);

    match (prompt.id.as_deref(), words.as_slice()) {
        (Some(id), [repo]) => StartPlan::Run {
            repo: (*repo).to_owned(),
            id: id.to_owned(),
        },
        (Some(id), _) => StartPlan::Invalid {
            message: format!("type one repo name for {id}, such as {example}"),
        },
        (None, [repo, id]) => StartPlan::Run {
            repo: (*repo).to_owned(),
            id: (*id).to_owned(),
        },
        (None, [id]) => match holds {
            [repo] => StartPlan::Run {
                repo: repo.clone(),
                id: (*id).to_owned(),
            },
            _ => StartPlan::AskRepo {
                id: (*id).to_owned(),
            },
        },
        (None, _) => StartPlan::Invalid {
            message: format!("type <repo> <id> or <id>, such as {example} 123"),
        },
    }
}

/// What a press of the kill key in `ws`'s sidebar does: the first arms the kill, a second within five seconds confirms it.
///
/// `orchestration` is whether `ws` is an orchestration tab, which cannot be killed.
#[must_use]
pub fn kill_step(ws: &str, orchestration: bool, armed_at_ms: Option<f64>, now_ms: f64) -> KillStep {
    if orchestration {
        return KillStep::Refuse {
            message: format!("{ws} is an orchestration tab. Only a workspace can be killed"),
        };
    }

    if armed_at_ms.is_some_and(|armed| now_ms - armed <= KILL_ARM_MS) {
        return KillStep::Kill;
    }

    KillStep::Arm {
        armed_at_ms: now_ms,
        message: format!(
            "press {KILL_KEY} again within {}s to kill {ws}. Unsaved work is lost",
            KILL_ARM_MS / 1000.0
        ),
    }
}
