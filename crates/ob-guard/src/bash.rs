//! The guard's Bash rules, for Claude only.
//!
//! The native-tools rule advises (a ban blocks); the per-item `gh` read nudge is judged only when the run keeps a record of recent reads,
//! else the call is [`Verdict::Deferred`].

use ob_shellview::{Invocation, Vocabulary};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use ob_proto::hook;
use ob_shellview::js::{group, is_match, re, replace_with};
use ob_shellview::{
    MAX_WATCH_SECONDS, backticked_data, cd_target, cd_unresolved, command_invocations, path_view,
    shell_only_watches, shell_view, shell_waits_in_loop,
};
use regress::Regex;

use crate::deny;
use crate::gh_direct::GhDirect;
use crate::local_dirs::Reach;
use crate::refusals::{
    CI_WAIT_REASON, SLEEP_LOOP_REASON, WATCH_REASON, check_wait_refusal, runner_refusal,
    runs_check, title_refusal, wrapper_refusal,
};
use crate::rules::{BARE_UP, BASH_RULES, GH_WRITES, REVIEW_BLOCK};
use crate::shared_git;
use crate::suggest::{suggest_check, unchecked_tool};
use crate::tools::{GhNudge, Scope, Setting, Verdict, propose_hint, root_config};

static PR_MERGE: LazyLock<Regex> =
    LazyLock::new(|| re(r"\bgh\b[^|;&\n]*\s(?:pr|stack)\s+merge\b", ""));
static PATH_TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"(?:^|[\s=:'"(<>])((?:~|\.\.)[^\s'";|&()<>]*|/[^\s'";|&()<>]*|[^\s'";|&()<>=:]+/[^\s'";|&()<>]*)"#,
        "g",
    )
});
static HOME_VAR: LazyLock<Regex> = LazyLock::new(|| re(r"\$\{?HOME\}?", "g"));
static OTHER_WS: LazyLock<Regex> = LazyLock::new(|| re(r"--ws[=\s]+(\S+)", ""));
static REDIRECT_TARGET: LazyLock<Regex> =
    LazyLock::new(|| re(r#"[<>][&|]?\s*(?:"([^"]*/[^"]*)"|'([^']*/[^']*)')"#, "g"));
static ATTACHED_FLAG: LazyLock<Regex> = LazyLock::new(|| re(r"^-[A-Za-z0-9]+?(?=[~/]|\.\.)", ""));
static SCOPED_CD: LazyLock<Regex> =
    LazyLock::new(|| re(r"^\s*(?:[({]|(?:(?:builtin|command)\s+)?pushd\b)", ""));
static SEPARATOR: LazyLock<Regex> = LazyLock::new(|| re(r"&&|\|\||;|\n", "g"));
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
        scope.vocabulary,
    ) {
        return Verdict::Block(reason);
    }

    // checked whole: the token scan below stops at a space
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
    let mut advice: Vec<String> = Vec::new();
    let with_home = replace_with(&HOME_VAR, command, true, |_| home.to_string());

    if let Some(reason) = shell_reason(&with_home, scope, &cwd, &mut advice) {
        return reason;
    }

    if let Some(floor) = ctx.check_call_ms
        && let Some(timeout) = ti.get("timeout").and_then(serde_json::Value::as_u64)
        && timeout < floor
        && runs_check(&shell_view(command))
    {
        return Verdict::Block(format!(
            "a check's Bash call is the outermost timeout: leave `timeout` unset or set it to at least {floor} ms"
        ));
    }

    if !ctx.check_wake {
        return advised(&advice);
    }

    let background = ti
        .get("run_in_background")
        .and_then(serde_json::Value::as_bool)
        == Some(true);
    // the call's own timeout ends a watch as `timeout` does
    let bounded = ti
        .get("timeout")
        .and_then(serde_json::Value::as_f64)
        .is_some_and(|ms| ms <= MAX_WATCH_SECONDS * 1000.0);

    check_wait_refusal(&shell_view(command), background)
        // a background loop that exits when ready is the replacement the reasons name
        .or_else(|| (!background && shell_waits_in_loop(command)).then_some(SLEEP_LOOP_REASON))
        .or_else(|| {
            (!background && !bounded && shell_only_watches(command, scope.vocabulary)).then_some(WATCH_REASON)
        })
        .map_or_else(
            || advised(&advice),
            |pattern| Verdict::Block(pattern.to_owned()),
        )
}

/// The review, title and deny rules of a `gh pr` write asked for through a native tool, read as its command.
pub(crate) fn pr_write_refusal(
    command: &str,
    ctx: &crate::tools::Ctx,
    vocabulary: Vocabulary,
) -> Option<String> {
    if ctx.setting == Setting::Review {
        return Some(REVIEW_BLOCK.to_owned());
    }
    if let Some(title) = title_refusal(&command_invocations(command, vocabulary)) {
        return Some(title);
    }
    match deny::first_match(&ctx.deny, command) {
        Ok(reason) => reason.map(str::to_owned),
        Err((rule, err)) => Some(unreadable_rule(rule, &err)),
    }
}

/// A later block wins over the advice.
fn advised(advice: &[String]) -> Verdict {
    if advice.is_empty() {
        Verdict::Allow
    } else {
        Verdict::Advice(advice.join("\n"))
    }
}

fn outside(scope: &Scope<'_>, abs: &Path) -> String {
    format!(
        "{} is outside workspace {}. Only {} is accessible",
        abs.display(),
        scope.ctx.ws,
        scope.ws_path.display()
    )
}

fn shell_reason(
    cmd: &str,
    scope: &Scope<'_>,
    cwd: &Path,
    advice: &mut Vec<String>,
) -> Option<Verdict> {
    let ctx = scope.ctx;
    // heredoc bodies, commit messages and echo strings are data the text rules would take for commands and paths
    let view = shell_view(cmd);
    let block = |reason: String| Some(Verdict::Block(reason));

    if let Some((_, reason)) = BASH_RULES.iter().find(|(rule, _)| is_match(rule, &view)) {
        return block(reason.clone());
    }
    if is_match(&BARE_UP, &view) {
        return block(
            "a bare `overbridge` is `up`, which is for the user, not a workspace Claude".to_owned(),
        );
    }

    let calls = command_invocations(cmd, scope.vocabulary);

    // before the runner ban, so `bunx nx run app:build` is sent to the check queue
    if let Some(unchecked) = unchecked_tool(&calls, &ctx.require_check, &ctx.require_check_scripts)
    {
        return block(unchecked_reason(
            suggest_check(&calls, &unchecked, &repo_of(scope, cwd)).as_ref(),
            &unchecked,
            &repo_of(scope, cwd),
        ));
    }

    if let Some(runner) = runner_refusal(cmd, scope.vocabulary) {
        return block(runner);
    }

    if crate::refusals::waits_on_ci(&calls) {
        return block(CI_WAIT_REASON.to_owned());
    }

    let calls_overbridge = calls
        .iter()
        .any(|call| matches!(call.program.as_str(), "overbridge" | "ws"));

    if let Some(wrapper) = wrapper_refusal(&view, calls_overbridge) {
        return block(wrapper);
    }

    if let Some(title) = title_refusal(&calls) {
        return block(title);
    }

    if let Some(ticks) = backticked_data(cmd) {
        return block(format!(
            "{ticks} is double-quoted with backticks. The shell runs them as commands and pastes their output into the text. Write the text to a file and pass it (`--body-file`, `git commit -F`), single-quote it, or use `$(cat <<'EOF' ... EOF)`"
        ));
    }

    let native = native_verdict(&calls, ctx);

    if let Some(reason) = native.block {
        return block(reason);
    }

    advice.extend(native.advice);

    if let Some(reason) = post_refusal(cmd, ctx, scope.vocabulary) {
        return block(reason.to_owned());
    }

    match deny::first_match(&ctx.deny, cmd) {
        Ok(Some(reason)) => return block(reason.to_owned()),
        Ok(None) => {}
        Err((rule, err)) => return block(unreadable_rule(rule, &err)),
    }

    // every `--ws`: the CLI honours the last one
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

    if let Some(reason) = path_reason(&view, scope, cwd)
        .or_else(|| raw_gh_reason(&view, cmd, scope, cwd, advice))
        .or_else(|| stack_reason(cmd, scope, cwd))
    {
        return block(reason);
    }

    // after the refusals that name a narrower command
    if ctx.gh_direct == GhDirect::Refused
        && let Some(reason) = crate::gh_direct::refusal(&calls)
    {
        return block(reason);
    }

    // last, so a blocked call is not recorded as a read. Advice only: a per-item read costs time, not safety
    match &ctx.gh_nudge {
        GhNudge::Off => None,
        GhNudge::Unrecorded => (!crate::gh_nudge::gh_reads(&view, cmd, scope.vocabulary)
            .is_empty())
        .then_some(Verdict::Deferred("gh nudge")),
        GhNudge::Record(name) => {
            advice.extend(crate::gh_nudge::gh_nudge(
                &view,
                cmd,
                &ctx.ws,
                name,
                scope.vocabulary,
            ));
            None
        }
    }
}

/// What the native-tool rule says about the `overbridge` commands among `calls`.
fn native_verdict(calls: &[Invocation], ctx: &crate::tools::Ctx) -> crate::native::Verdict {
    let invocations: Vec<Vec<String>> = calls
        .iter()
        .filter(|call| matches!(call.program.as_str(), "overbridge" | "ws"))
        .map(|call| call.args.clone())
        .collect();

    crate::native::verdict(
        &invocations,
        &crate::native::Policy {
            mode: ctx.native,
            allow: &ctx.native_allow,
            who: crate::native::Who::Workspace,
            loaded: ctx.native_loaded,
        },
    )
}

fn stack_reason(cmd: &str, scope: &Scope<'_>, cwd: &Path) -> Option<String> {
    crate::stack_gate::refusal(cmd, scope.ctx.next_major, scope.vocabulary).or_else(|| {
        crate::stack_rebase::refusal(
            cmd,
            cwd,
            &|dir, part| scope.expand_in(dir, part),
            &|tree| scope.own(tree),
            scope.vocabulary,
        )
    })
}

fn post_refusal(
    cmd: &str,
    ctx: &crate::tools::Ctx,
    vocabulary: Vocabulary,
) -> Option<&'static str> {
    if ctx.setting == Setting::Review
        && (GH_WRITES.iter().any(|pattern| is_match(pattern, cmd))
            || crate::gh_write::gh_write(cmd, vocabulary).is_some())
    {
        return Some(REVIEW_BLOCK);
    }

    if is_match(&PR_MERGE, cmd)
        && !cmd.contains("--disable-auto")
        && ob_fs::has_workspace_draft(&ctx.root.join(".overbridge"), &ctx.ws)
    {
        return Some(ob_fs::DRAFT_HOLD);
    }

    crate::gh_write::posts_comment(cmd, vocabulary)
        .then(|| {
            comment_refusal(
                ctx,
                crate::gh_write::named_repos(cmd, vocabulary),
                vocabulary,
            )
        })
        .flatten()
}

/// Why the workspace's repos or a repo named outright refuse a posted comment, if one does.
pub(crate) fn comment_refusal(
    ctx: &crate::tools::Ctx,
    named: Vec<String>,
    vocabulary: Vocabulary,
) -> Option<&'static str> {
    ob_config::comment_mode(
        &ctx.root,
        Some(&ctx.ws),
        ctx.repos.iter().flatten().cloned().chain(named),
        vocabulary,
    )
    .refusal()
}

/// Raw `gh` calls a native command answers, unless `gh-bulk.nudge` is off: refused on the next
/// major, except that a Copilot review request is only advised against on stable.
fn raw_gh_reason(
    view: &str,
    cmd: &str,
    scope: &Scope<'_>,
    cwd: &Path,
    advice: &mut Vec<String>,
) -> Option<String> {
    let ctx = scope.ctx;

    if ctx.gh_nudge == GhNudge::Off {
        return None;
    }
    let repos = ctx.repos.as_deref();

    if ctx.next_major {
        let reads: Vec<_> = crate::log_reads::log_reads(view, scope.vocabulary)
            .into_iter()
            .filter(|read| crate::log_reads::served(read, &scope.ws_path, repos))
            .collect();

        if !reads.is_empty() {
            return Some(crate::log_reads::refusal(&reads, &repo_of(scope, cwd)));
        }
    }
    let posts: Vec<_> =
        crate::review_posts::review_posts(cmd, scope.vocabulary, &ctx.bot_reviewers)
            .into_iter()
            .filter(|post| crate::log_reads::held(post.repo.as_deref(), &scope.ws_path, repos))
            .collect();
    let said =
        (!posts.is_empty()).then(|| crate::review_posts::advice(&posts, &repo_of(scope, cwd)))?;

    if ctx.next_major {
        return Some(said);
    }
    advice.push(said);
    None
}

/// A relative path is read after the earlier `cd`s; a `cd` that may have failed (`cd x || ...`, `cd x; ...`) leaves both folders in play.
fn path_reason(view: &str, scope: &Scope<'_>, cwd: &Path) -> Option<String> {
    let shown = path_view(view);
    let mut dirs: Vec<PathBuf> = vec![cwd.to_path_buf()];
    let mut from = 0;
    // after a `cd` the guard cannot resolve, a relative path names an unknown folder
    let mut lost = false;
    // only `cd` and `mkdir` leave the folders a link goes into as they are on disk now
    let mut settled = true;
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
        let quoted = REDIRECT_TARGET
            .find_iter(piece)
            .filter_map(|matched| group(&matched, piece, 1).or_else(|| group(&matched, piece, 2)));
        let mut tokens: Vec<&str> = PATH_TOKEN
            .find_iter(piece)
            .filter_map(|matched| group(&matched, piece, 1))
            .flat_map(with_attached_value)
            .chain(quoted)
            .collect();
        if lost && let Some(token) = tokens.iter().find(|token| !token.starts_with(['/', '~'])) {
            return Some(format!(
                "{token} follows a cd to a folder the guard cannot resolve. Use absolute paths or `git -C`"
            ));
        }

        let linked = crate::ln::named(piece, scope, &dirs, &mut tokens, &mut settled);

        let paths: Vec<PathBuf> = dirs
            .iter()
            .flat_map(|dir| tokens.iter().map(move |token| scope.expand_in(dir, token)))
            .chain(linked)
            .collect();

        if let Some(abs) = paths.iter().find(|abs| scope.foreign(abs)).cloned() {
            let hint = if abs == root_config(&scope.ctx.root) {
                format!(
                    ". Read the root config.yml with the Read tool. {}",
                    propose_hint(&scope.ctx.root)
                )
            } else {
                String::new()
            };

            return Some(format!("{}{hint}", outside(scope, &abs)));
        }

        if !files_a_request(piece)
            && let Some(reason) = paths
                .iter()
                .find_map(|abs| crate::local_dirs::refusal(scope, abs, Reach::Shell))
        {
            return Some(reason);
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

            if let Some(reason) = moved
                .iter()
                .find_map(|to| crate::local_dirs::refusal(scope, to, Reach::Shell))
            {
                return Some(reason);
            }

            dirs = if sep == Some("&&") && !is_match(&SCOPED_CD, piece) {
                moved
            } else {
                union_dirs(dirs, moved)
            };
        }
    }

    None
}

/// `overbridge request ... -- <argv>` runs nothing here: the user approves it first. A redirect or substitution in it
/// does run here.
fn files_a_request(piece: &str) -> bool {
    let mut words = piece.split_whitespace();

    matches!(
        (words.next(), words.next()),
        (Some("overbridge" | "ob" | "ws"), Some("request"))
    ) && !["<", ">", "|", "&", "`", "$("]
        .iter()
        .any(|run| piece.contains(run))
}

fn with_attached_value(token: &str) -> impl Iterator<Item = &str> {
    let value = ATTACHED_FLAG
        .find(token)
        .and_then(|flag| token.get(flag.end()..));

    std::iter::once(token).chain(value)
}

fn union_dirs(mut dirs: Vec<PathBuf>, moved: Vec<PathBuf>) -> Vec<PathBuf> {
    for matched in moved {
        if !dirs.contains(&matched) {
            dirs.push(matched);
        }
    }
    dirs
}

/// The first folder under the workspace, else the only repo, else a placeholder.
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

fn unchecked_reason(exact: Option<&String>, unchecked: &str, repo: &str) -> String {
    let instead = exact.map_or_else(
        || format!("run it as `overbridge check {repo} -- <the same command>`"),
        |err| format!("run exactly: `{err}`"),
    );

    format!(
        "{unchecked} is a compile or test run, so it goes through the check queue: {instead}. There it waits behind every workspace's checks instead of loading the machine beside them. Package runners (bunx, npx, pnpm dlx, bun x) are not needed. A check runs package bins by name. Builds go through `--graph-build`, one project at a time in dependency order. A long-running server goes through `overbridge app`"
    )
}

fn unreadable_rule(rule: &crate::config::Deny, err: &regress::Error) -> String {
    format!(
        "internal error, blocking to be safe: guard.deny pattern {}: {err}",
        rule.regex
    )
}
