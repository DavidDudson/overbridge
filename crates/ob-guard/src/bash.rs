//! The Bash rules of `check` in `src/guard.ts` (`shellReason`), for Claude only.
//!
//! The native-tools rule gives advice (a ban blocks); the per-item `gh` read nudge is judged only when the run keeps the record of
//! recent reads, else the call is [`Verdict::Deferred`].

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use ob_proto::hook;
use ob_shellview::js::{group, is_match, re, replace_with};
use ob_shellview::{
    backticked_data, cd_target, cd_unresolved, command_invocations, path_view, shell_view,
};
use regress::Regex;

use crate::deny;
use crate::paths::is_inside;
use crate::refusals::{
    CI_WAIT_REASON, check_wait_refusal, runner_refusal, title_refusal, wrapper_refusal,
};
use crate::rules::{AGENTS_MANAGED, AGY_BASH_RULES, BASH_RULES, GH_WRITES, REVIEW_BLOCK};
use crate::shared_git;
use crate::suggest::{suggest_check, unchecked_tool};
use crate::tools::{Agent, GhNudge, Scope, Setting, Verdict, propose_hint, root_config};

/// Path tokens in a shell command: absolute, home-relative, parent-relative, or any word with a `/` (`app/../../ws2`).
static PATH_TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"(?:^|[\s=:'"(<>])((?:~|\.\.)[^\s'";|&()<>]*|/[^\s'";|&()<>]*|[^\s'";|&()<>=:]+/[^\s'";|&()<>]*)"#,
        "g",
    )
});
static HOME_VAR: LazyLock<Regex> = LazyLock::new(|| re(r"\$\{?HOME\}?", "g"));
static OTHER_WS: LazyLock<Regex> = LazyLock::new(|| re(r"--ws[=\s]+(\S+)", ""));
static SEPARATOR: LazyLock<Regex> = LazyLock::new(|| re(r"&&|\|\||;|\n", "g"));
static GH_READ: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"(?:^|[\s;&|(\x60]|(?<=sh\s+-\w*c\s+['"]))gh\s+(?:(?:issue|pr)\s+(?:view|list|checks)|search\s+(?:issues|prs))\b"#,
        "",
    )
});

/// The Bash call's verdict.
pub(crate) fn check(input: &hook::Input, scope: &Scope<'_>) -> Verdict {
    let ctx = scope.ctx;
    let cwd = scope.cwd();

    // first, so the denial names the alternative instead of "outside workspace"
    if let Some(reason) = shared_git::rebase_reason(
        input
            .tool_input
            .as_ref()
            .and_then(|text| text.get("command"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default(),
        &cwd,
        &|dir, part| scope.expand_in(dir, part),
        &|abs| scope.shared(abs),
    ) {
        return Verdict::Block(reason);
    }

    // the folder the command runs in, whole: the token scan below stops at a space in it
    if scope.foreign(&cwd) {
        return Verdict::Block(outside(scope, &cwd));
    }

    let empty = serde_json::Map::new();
    let ti = input.tool_input.as_ref().unwrap_or(&empty);
    let command = ti
        .get("command")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();

    if ctx.agent == Agent::Agy && is_inside(&cwd, &scope.ws_path.join(".agents")) {
        return Verdict::Block(AGENTS_MANAGED.to_owned());
    }

    // a script's string literals (agy's run_workflow) are each checked as a command of their own, so anchored rules see them
    let literals = ti
        .get("commands")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str);
    let all: Vec<&str> = std::iter::once(command).chain(literals).collect();
    let home = ctx.home.to_string_lossy();
    let mut advice: Vec<String> = Vec::new();

    for (idx, each) in all.iter().enumerate() {
        let with_home = replace_with(&HOME_VAR, each, true, |_| home.to_string());

        // only the Bash command is shell text; an agy script literal keeps every string visible
        if let Some(reason) = shell_reason(&with_home, scope, &cwd, &mut advice, idx == 0) {
            return reason;
        }
    }

    if !ctx.check_wake {
        return advised(&advice);
    }

    let background = ti
        .get("run_in_background")
        .and_then(serde_json::Value::as_bool)
        == Some(true);

    all.iter()
        .find_map(|each| check_wait_refusal(&shell_view(each), background))
        .map_or_else(
            || advised(&advice),
            |pattern| Verdict::Block(pattern.to_owned()),
        )
}

/// Allow, with the advice the rules gave on the way (a later block wins over it, as in the TypeScript guard).
fn advised(advice: &[String]) -> Verdict {
    if advice.is_empty() {
        Verdict::Allow
    } else {
        Verdict::Advice(advice.join("\n"))
    }
}

fn outside(scope: &Scope<'_>, abs: &Path) -> String {
    format!(
        "{} is outside workspace {}; only {} is accessible",
        abs.display(),
        scope.ctx.ws,
        scope.ws_path.display()
    )
}

/// The first rule that decides `cmd`: a block, a deferral, or `None` for allow. A rule that only advises pushes its text to `advice`.
fn shell_reason(
    cmd: &str,
    scope: &Scope<'_>,
    cwd: &Path,
    advice: &mut Vec<String>,
    is_shell: bool,
) -> Option<Verdict> {
    let ctx = scope.ctx;
    // the text rules read the command without its data (heredoc bodies, commit messages, echo strings), which they would otherwise take for commands and paths
    let view = if is_shell {
        shell_view(cmd)
    } else {
        cmd.to_owned()
    };
    let block = |reason: String| Some(Verdict::Block(reason));

    if let Some((_, reason)) = BASH_RULES.iter().find(|(rule, _)| is_match(rule, &view)) {
        return block(reason.clone());
    }

    let calls = command_invocations(cmd);

    // before the runner ban: `bunx nx run app:build` is a compile that belongs in the queue, and the reply says how
    if let Some(unchecked) = unchecked_tool(&calls, &ctx.require_check, &ctx.require_check_scripts)
    {
        return block(unchecked_reason(
            suggest_check(&calls, &unchecked, &repo_of(scope, cwd)).as_ref(),
            &unchecked,
            &repo_of(scope, cwd),
        ));
    }

    if let Some(runner) = runner_refusal(cmd) {
        return block(runner);
    }

    if crate::refusals::waits_on_ci(&calls) {
        return block(CI_WAIT_REASON.to_owned());
    }

    let calls_overbridge = calls
        .iter()
        .any(|call| matches!(call.program.as_str(), "overbridge" | "ws"));

    if let Some(wrapper) = is_shell
        .then(|| wrapper_refusal(&view, calls_overbridge))
        .flatten()
    {
        return block(wrapper);
    }

    if let Some(title) = is_shell.then(|| title_refusal(&calls)).flatten() {
        return block(title);
    }

    if let Some(ticks) = is_shell.then(|| backticked_data(cmd)).flatten() {
        return block(format!(
            "{ticks} is double-quoted with backticks, which the shell runs as commands and pastes their output into the text: write the text to a file and pass it (`--body-file`, `git commit -F`), single-quote it, or use `$(cat <<'EOF' ... EOF)`"
        ));
    }

    let invocations: Vec<Vec<String>> = calls
        .iter()
        .filter(|call| matches!(call.program.as_str(), "overbridge" | "ws"))
        .map(|call| call.args.clone())
        .collect();
    let native = if is_shell && ctx.agent != Agent::Agy {
        crate::native::verdict(
            &invocations,
            &crate::native::Policy {
                mode: ctx.native,
                allow: &ctx.native_allow,
                who: crate::native::Who::Workspace,
                loaded: ctx.native_loaded,
            },
        )
    } else {
        crate::native::Verdict::default()
    };

    if let Some(reason) = native.block {
        return block(reason);
    }

    advice.extend(native.advice);

    if ctx.setting == Setting::Review && GH_WRITES.iter().any(|pattern| is_match(pattern, cmd)) {
        return block(REVIEW_BLOCK.to_owned());
    }

    if ctx.agent == Agent::Agy
        && let Some((_, reason)) = AGY_BASH_RULES
            .iter()
            .find(|(pattern, _)| is_match(pattern, cmd))
    {
        return block((*reason).to_owned());
    }

    match deny::first_match(&ctx.deny, cmd) {
        Ok(Some(reason)) => return block(reason.to_owned()),
        Ok(None) => {}
        Err((rule, err)) => return block(unreadable_rule(rule, &err)),
    }

    // every `--ws`, not the first: the CLI honours the last one
    if let Some(other) = OTHER_WS
        .find_iter(&view)
        .filter_map(|matched| group(&matched, &view, 1))
        .find(|opts| *opts != ctx.ws)
    {
        return block(format!(
            "workspace {} cannot act on workspace {other}",
            ctx.ws
        ));
    }

    if let Some(reason) = path_reason(&view, scope, cwd) {
        return block(reason);
    }

    // last, so a call another rule blocks is not recorded as a read
    match &ctx.gh_nudge {
        GhNudge::Off => None,
        GhNudge::Unrecorded => is_match(&GH_READ, &view).then_some(Verdict::Deferred("gh nudge")),
        GhNudge::Record(name) => {
            crate::gh_nudge::gh_nudge(&view, cmd, &ctx.ws, name).map(Verdict::Block)
        }
    }
}

/// The paths `view` names, each read from the folder the commands before it have `cd`-ed to: a relative path means what it does after
/// `cd app && rg x ../lib`, and a `cd` that may have failed (`cd x || ...`, `cd x; ...`) leaves both folders in play.
fn path_reason(view: &str, scope: &Scope<'_>, cwd: &Path) -> Option<String> {
    let shown = path_view(view);
    let mut dirs: Vec<PathBuf> = vec![cwd.to_path_buf()];
    let mut from = 0;
    // a `cd` the guard could not resolve ran: a relative path after it means a folder it cannot name
    let mut lost = false;
    let mut pieces: Vec<(&str, Option<&str>)> = Vec::new();

    for sep in SEPARATOR.find_iter(&shown) {
        pieces.push((
            shown.get(from..sep.start()).unwrap_or_default(),
            shown.get(sep.range()),
        ));
        from = sep.end();
    }

    pieces.push((shown.get(from..).unwrap_or_default(), None));

    for (piece, sep) in pieces {
        let tokens: Vec<&str> = PATH_TOKEN
            .find_iter(piece)
            .filter_map(|matched| group(&matched, piece, 1))
            .collect();
        if lost && let Some(token) = tokens.iter().find(|token| !token.starts_with(['/', '~'])) {
            return Some(format!(
                "{token} follows a cd to a folder the guard cannot resolve; use absolute paths or `git -C`"
            ));
        }

        let named = dirs
            .iter()
            .flat_map(|dir| tokens.iter().map(move |token| scope.expand_in(dir, token)))
            .find(|abs| scope.foreign(abs));

        if let Some(abs) = named {
            let hint = if abs == root_config(&scope.ctx.root) {
                format!(
                    ". Read the root config.yml with the Read tool. {}",
                    propose_hint()
                )
            } else {
                String::new()
            };

            return Some(format!("{}{hint}", outside(scope, &abs)));
        }

        lost |= cd_unresolved(piece);

        // a bare `cd` goes home
        let target = cd_target(piece).or_else(|| (piece.trim() == "cd").then(|| "~".to_owned()));

        if let Some(target) = target {
            let moved: Vec<PathBuf> = dirs
                .iter()
                .map(|dep| scope.expand_in(dep, &target))
                .collect();

            if let Some(bad) = moved.iter().find(|matched| scope.foreign(matched)) {
                return Some(outside(scope, bad));
            }

            dirs = if sep == Some("&&") {
                moved
            } else {
                union_dirs(dirs, moved)
            };
        }
    }

    None
}

/// `dirs` followed by each of `moved` it lacks.
fn union_dirs(mut dirs: Vec<PathBuf>, moved: Vec<PathBuf>) -> Vec<PathBuf> {
    for matched in moved {
        if !dirs.contains(&matched) {
            dirs.push(matched);
        }
    }
    dirs
}

/// The repo a command in `cwd` belongs to: the first folder under the workspace, else the workspace's only repo, else a placeholder.
fn repo_of(scope: &Scope<'_>, cwd: &Path) -> String {
    let first = cwd
        .strip_prefix(&scope.ws_path)
        .ok()
        .and_then(|rel| rel.components().next())
        .and_then(|call| call.as_os_str().to_str())
        .filter(|file| !file.starts_with('.'))
        .filter(|file| {
            scope
                .ctx
                .repos
                .as_ref()
                .is_none_or(|repos| repos.iter().any(|reason| reason == file))
        });

    match (first, scope.ctx.repos.as_deref()) {
        (Some(file), _) => file.to_owned(),
        (None, Some([only])) => only.clone(),
        _ => "<repo>".to_owned(),
    }
}

/// The block message for a compile or test run outside the check queue: the exact `overbridge check` command to run instead.
fn unchecked_reason(exact: Option<&String>, unchecked: &str, repo: &str) -> String {
    let instead = exact.map_or_else(
        || format!("run it as `overbridge check {repo} -- <the same command>`"),
        |err| format!("run exactly: `{err}`"),
    );

    format!(
        "{unchecked} is a compile or test run, so it goes through the check queue, where it waits behind every workspace's checks instead of loading the machine beside them: {instead}. Package runners (bunx, npx, pnpm dlx, bun x) are not needed: a check runs package bins by name, and builds go through `--graph-build`, one project at a time in dependency order. A long-running server goes through `overbridge app`"
    )
}

/// The block reason for a `guard.deny` pattern that does not compile.
fn unreadable_rule(rule: &crate::config::Deny, err: &regress::Error) -> String {
    format!(
        "internal error, blocking to be safe: guard.deny pattern {}: {err}",
        rule.regex
    )
}
