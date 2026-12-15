//! The Bash rules of `check` in `src/guard.ts` (`shellReason`), for a workspace's Claude: the text rules, the check queue, the review
//! environment's GitHub rules, the `guard.deny` rules and the paths a command names.
//!
//! Two rules are not judged here and make the call [`Verdict::Deferred`]: the native-tools verdict (it needs the tool table) and
//! the per-item `gh` read nudge (it needs the workspace's record of recent reads). Agy's own rules are not here either: only Claude's
//! calls are compared.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use ob_proto::hook::HookInput;
use ob_shellview::js::{group, is_match, re, replace_with};
use ob_shellview::{backticked_data, cd_target, command_invocations, path_view, shell_view};
use regress::Regex;

use crate::deny;
use crate::refusals::{
    CI_WAIT_REASON, check_wait_refusal, runner_refusal, title_refusal, wrapper_refusal,
};
use crate::rules::{BASH_RULES, GH_WRITES, REVIEW_BLOCK};
use crate::suggest::{suggest_check, unchecked_tool};
use crate::tools::{NativeMode, Scope, Verdict, propose_hint, root_config};

/// Absolute, home-relative or parent-relative path tokens in a shell command.
static PATH_TOKEN: LazyLock<Regex> =
    LazyLock::new(|| re(r#"(?:^|[\s=:'"(<>])((?:~|\.\.|/)[^\s'";|&()<>]*)"#, "g"));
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
pub(crate) fn check(input: &HookInput, scope: &Scope<'_>) -> Verdict {
    let ctx = scope.ctx;
    let cwd = scope.cwd();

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
    let home = ctx.home.to_string_lossy();
    let with_home = replace_with(&HOME_VAR, command, true, |_| home.to_string());

    if let Some(reason) = shell_reason(&with_home, scope, &cwd) {
        return reason;
    }

    if !ctx.check_wake {
        return Verdict::Allow;
    }

    let background = ti
        .get("run_in_background")
        .and_then(serde_json::Value::as_bool)
        == Some(true);

    check_wait_refusal(&shell_view(command), background)
        .map_or(Verdict::Allow, |r| Verdict::Block(r.to_owned()))
}

fn outside(scope: &Scope<'_>, abs: &Path) -> String {
    format!(
        "{} is outside workspace {}; only {} is accessible",
        abs.display(),
        scope.ctx.ws,
        scope.ws_path.display()
    )
}

/// The first rule that decides `cmd`: a block, a deferral, or `None` for allow.
fn shell_reason(cmd: &str, scope: &Scope<'_>, cwd: &Path) -> Option<Verdict> {
    let ctx = scope.ctx;
    // the text rules read the command without its data (heredoc bodies, commit messages, echo strings), which they would otherwise take for commands and paths
    let view = shell_view(cmd);
    let block = |reason: String| Some(Verdict::Block(reason));

    if let Some((_, reason)) = BASH_RULES.iter().find(|(r, _)| is_match(r, &view)) {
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
        .any(|c| matches!(c.program.as_str(), "overbridge" | "ws"));

    if let Some(wrapper) = wrapper_refusal(&view, calls_overbridge) {
        return block(wrapper);
    }

    if let Some(title) = title_refusal(&calls) {
        return block(title);
    }

    if let Some(ticks) = backticked_data(cmd) {
        return block(format!(
            "{ticks} is double-quoted with backticks, which the shell runs as commands and pastes their output into the text: write the text to a file and pass it (`--body-file`, `git commit -F`), single-quote it, or use `$(cat <<'EOF' ... EOF)`"
        ));
    }

    // the native-tools verdict needs the tool table: a call it might advise on or ban is not compared
    if ctx.native != NativeMode::Off
        && calls.iter().any(|c| {
            matches!(c.program.as_str(), "overbridge" | "ws")
                && !matches!(c.args.first().map(String::as_str), Some("check" | "shell"))
        })
    {
        return Some(Verdict::Deferred("native tools"));
    }

    if ctx.review && GH_WRITES.iter().any(|r| is_match(r, cmd)) {
        return block(REVIEW_BLOCK.to_owned());
    }

    match deny::first_match(&ctx.deny, cmd) {
        Ok(Some(reason)) => return block(reason.to_owned()),
        Ok(None) => {}
        Err(e) => return block(format!("internal error, blocking to be safe: {e}")),
    }

    if let Some(other) = OTHER_WS
        .find(&view)
        .and_then(|m| group(&m, &view, 1))
        .filter(|o| *o != ctx.ws)
    {
        return block(format!(
            "workspace {} cannot act on workspace {other}",
            ctx.ws
        ));
    }

    if let Some(reason) = path_reason(&view, scope, cwd) {
        return block(reason);
    }

    // last, so a call another rule blocks is not recorded as a read: the nudge needs the record of recent reads
    (ctx.gh_nudge && is_match(&GH_READ, &view)).then_some(Verdict::Deferred("gh nudge"))
}

/// The paths `view` names, each read from the folder the commands before it have `cd`-ed to: a relative path means what it does after
/// `cd app && rg x ../lib`, and a `cd` that may have failed (`cd x || ...`, `cd x; ...`) leaves both folders in play.
fn path_reason(view: &str, scope: &Scope<'_>, cwd: &Path) -> Option<String> {
    let shown = path_view(view);
    let mut dirs: Vec<PathBuf> = vec![cwd.to_path_buf()];
    let mut from = 0;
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
        let named = PATH_TOKEN
            .find_iter(piece)
            .filter_map(|m| group(&m, piece, 1))
            .flat_map(|token| dirs.iter().map(move |dir| (dir, token)))
            .map(|(dir, token)| scope.expand_in(dir, token))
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

        if let Some(target) = cd_target(piece) {
            let moved: Vec<PathBuf> = dirs.iter().map(|d| scope.expand_in(d, &target)).collect();

            if let Some(bad) = moved.iter().find(|m| scope.foreign(m)) {
                return Some(outside(scope, bad));
            }

            dirs = if sep == Some("&&") {
                moved
            } else {
                let mut all = dirs;

                for m in moved {
                    if !all.contains(&m) {
                        all.push(m);
                    }
                }

                all
            };
        }
    }

    None
}

/// The repo a command in `cwd` belongs to: the first folder under the workspace, else the workspace's only repo, else a placeholder.
fn repo_of(scope: &Scope<'_>, cwd: &Path) -> String {
    let first = cwd
        .strip_prefix(&scope.ws_path)
        .ok()
        .and_then(|rel| rel.components().next())
        .and_then(|c| c.as_os_str().to_str())
        .filter(|f| !f.starts_with('.'))
        .filter(|f| {
            scope
                .ctx
                .repos
                .as_ref()
                .is_none_or(|repos| repos.iter().any(|r| r == f))
        });

    match (first, scope.ctx.repos.as_deref()) {
        (Some(f), _) => f.to_owned(),
        (None, Some([only])) => only.clone(),
        _ => "<repo>".to_owned(),
    }
}

/// The block message for a compile or test run outside the check queue: the exact `overbridge check` command to run instead.
fn unchecked_reason(exact: Option<&String>, unchecked: &str, repo: &str) -> String {
    let instead = exact.map_or_else(
        || format!("run it as `overbridge check {repo} -- <the same command>`"),
        |e| format!("run exactly: `{e}`"),
    );

    format!(
        "{unchecked} is a compile or test run, so it goes through the check queue, where it waits behind every workspace's checks instead of loading the machine beside them: {instead}. Package runners (bunx, npx, pnpm dlx, bun x) are not needed: a check runs package bins by name, and builds go through `--graph-build`, one project at a time in dependency order. A long-running server goes through `overbridge app`"
    )
}
