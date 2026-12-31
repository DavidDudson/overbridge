use std::collections::HashMap;
use std::path::PathBuf;

use ob_action::{DiffView, HeldMark};
use ob_diff::parse_diff;
use ob_gui_api::{Key, KeyOutcome, Modifiers, Pane as _, Theme};
use ob_gui_diff::{Card, CardId, CodeRef, Findings, PrHead, RepoSection, Thread, Threads};
use ob_gui_diff_gpui::{DiffPane, Effect, Event, Mode, Pick, Viewed};
use ob_gui_views::{Fetch as _, HeldPane, Picked, ReviewTarget, Spot};
use ob_proto::gui::{DiffNotes, FindingSeverity, HeldReview, PrThreads};
use serde::de::DeserializeOwned;

use ob_gui_views::{ActionCall, PendingLines};

use crate::daemon::Daemon;
use crate::diffs::{focus_of, pane_config};
use crate::viewed_file;

/// A write to the pending review that needs no confirmation, or why it was not sent.
pub(crate) struct Post {
    pub(crate) call: Result<ActionCall, String>,
    /// Whether the pane's comment box waits for it.
    pub(crate) saving: bool,
}

pub(crate) struct Ask {
    pub(crate) title: &'static str,
    pub(crate) confirm: &'static str,
    pub(crate) said: String,
    pub(crate) call: ActionCall,
    pub(crate) replying: Option<String>,
}

struct NewComment<'a> {
    path: &'a str,
    line: u64,
    start: Option<u64>,
    start_left: bool,
    left: bool,
    id: Option<&'a str>,
    body: &'a str,
}

type Read = (
    ReviewTarget,
    Result<DiffView, String>,
    Result<PrThreads, String>,
);

pub(crate) struct DiffJob {
    pub(crate) ticket: u64,
    targets: Vec<ReviewTarget>,
    span: Span,
}

pub(crate) struct ReadDiffs {
    pub(crate) ticket: u64,
    pub(crate) reads: Vec<Read>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Span {
    #[default]
    SinceApproval,
    Whole,
}

fn path_of(target: &ReviewTarget, span: Span) -> String {
    let path = format!(
        "/view/pr-diff?repo={}&number={}",
        target.repo, target.number
    );
    match &target.since {
        Some(commit) if span == Span::SinceApproval => format!("{path}&since={commit}"),
        _ => path,
    }
}

fn threads_path(target: &ReviewTarget, span: Span) -> String {
    let path = format!(
        "/view/pr-threads?repo={}&number={}",
        target.repo, target.number
    );
    match &target.since {
        Some(commit) if span == Span::SinceApproval => format!("{path}&since={commit}"),
        _ => path,
    }
}

fn read<View: DeserializeOwned>(daemon: Option<&Daemon>, path: &str) -> Result<View, String> {
    let daemon = daemon.ok_or("No server: cannot load the diff")?;
    let body = daemon.get(path).map_err(|error| error.to_string())?;
    serde_json::from_str(&body).map_err(|error| error.to_string())
}

impl DiffJob {
    pub(crate) fn load(self, daemon: Option<&Daemon>) -> ReadDiffs {
        ReadDiffs {
            ticket: self.ticket,
            reads: self
                .targets
                .into_iter()
                .map(|target| {
                    let found = read(daemon, &path_of(&target, self.span));
                    let threads = read(daemon, &threads_path(&target, self.span));
                    (target, found, threads)
                })
                .collect(),
        }
    }
}

/// The PR, file and lines of the row the diff last moved to.
type Followed = (u64, String, Option<(u64, u64)>);

/// One repo of a read: its diff, its notes and why it could not be read.
type Part = (String, Option<DiffNotes>, Option<String>);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Shown {
    #[default]
    Beside,
    Full,
    /// Full, with the held pane under it once a key reached it, so that what it says about that
    /// key is read.
    OverHeld,
}

#[derive(Default)]
pub(crate) struct ReviewDiff {
    ask: Option<Ask>,
    post: Option<Post>,
    /// The pending review comments on each PR, as of the last read.
    pending: HashMap<String, usize>,
    layout: Option<Mode>,
    targets: Vec<ReviewTarget>,
    /// The PRs the pane shows, which the ones asked for run ahead of.
    installed: Vec<ReviewTarget>,
    ticket: u64,
    pane: Option<DiffPane>,
    /// The finding the diff was last moved to, so a redraw moves it no more.
    followed: Option<Followed>,
    read: Vec<(String, Option<String>)>,
    /// The last good read of each PR, by the path it was read from.
    good: HashMap<String, Vec<Part>>,
    sections: Vec<(String, u64, usize)>,
    loading: bool,
    stale: bool,
    shown: Shown,
    span: Span,
    /// The viewed marks, by `pr:<repo>#<number>`.
    viewed: Viewed,
    /// Where they are kept; none in a stub window, which keeps them until it closes.
    kept: Option<PathBuf>,
}

fn same_prs(left: &[ReviewTarget], right: &[ReviewTarget]) -> bool {
    let id = |target: &ReviewTarget| (target.repo.clone(), target.number, target.since.clone());
    left.iter().map(id).eq(right.iter().map(id))
}

fn shares_pr(left: &[ReviewTarget], right: &[ReviewTarget]) -> bool {
    left.iter().any(|old| {
        right
            .iter()
            .any(|new| new.repo == old.repo && new.number == old.number)
    })
}

fn findings_of(review: Option<&HeldReview>, sections: &[(String, u64, usize)]) -> Findings {
    let Some(review) = review else {
        return Findings::default();
    };
    let replaced = |id| review.drafts.iter().any(|draft| draft.finding == Some(id));
    let found = review
        .held
        .iter()
        .flat_map(|held| &held.findings)
        .map(|found| {
            let mark = HeldMark {
                repo: review.slug.clone(),
                file: found.file.clone(),
                line: usize::try_from(found.line).unwrap_or(0),
                severity: found.severity,
                keep: found.send && !replaced(found.id),
                stale: review.new_commits == Some(true),
                summary: found.summary.clone(),
            };
            let card = Card {
                id: CardId::Finding(found.id),
                send: found.send,
                detail: vec![found.detail.clone(), found.suggestion.clone()],
            };
            (mark, card)
        });
    // A removed line has no number on the new side, so it is listed above the diff.
    let own = review.drafts.iter().map(|draft| {
        let mark = HeldMark {
            repo: review.slug.clone(),
            file: draft.file.clone(),
            line: usize::try_from(draft.line).unwrap_or(0),
            severity: FindingSeverity::Nit,
            keep: true,
            stale: draft.stale || draft.left || review.new_commits == Some(true),
            summary: format!("Your comment: {}", draft.body),
        };
        let card = Card {
            id: CardId::Draft(draft.id),
            send: true,
            detail: Vec::new(),
        };
        (mark, card)
    });
    let cards = found.chain(own).collect();
    let files = sections
        .iter()
        .flat_map(|(repo, number, files)| {
            let held_here = *number == review.pr && repo.eq_ignore_ascii_case(&review.slug);
            let name = if held_here {
                review.slug.clone()
            } else {
                format!("{repo}#{number}")
            };
            std::iter::repeat_n(name, *files)
        })
        .collect();

    Findings::with_cards(cards).in_repos(files)
}

fn threads_key(target: &ReviewTarget) -> String {
    format!("{}#{}", target.repo, target.number)
}

fn shortfall(threads: &Result<PrThreads, String>) -> Option<String> {
    match threads {
        Ok(found) => found
            .error
            .as_ref()
            .map(|error| format!("Threads: {error}"))
            .or_else(|| found.cut.then(|| "Threads: not all were read".to_owned())),
        Err(error) => Some(format!("Threads: {error}")),
    }
}

fn both(diff: Option<String>, threads: Option<String>) -> Option<String> {
    match (diff, threads) {
        (Some(diff), Some(threads)) => Some(format!("{diff} \u{b7} {threads}")),
        (diff, threads) => diff.or(threads),
    }
}

fn head_of(target: &ReviewTarget) -> PrHead {
    PrHead {
        order: target.order,
        number: target.number,
        ci: target.ci.clone(),
    }
}

impl ReviewDiff {
    /// Keeps the viewed marks under `root`, starting from those already there.
    pub(crate) fn keeping(root: PathBuf) -> Self {
        Self {
            viewed: viewed_file::load(&root),
            kept: Some(root),
            ..Self::default()
        }
    }

    /// Each file's review, as the sections lay the files out.
    fn file_reviews(sections: &[(String, u64, usize)]) -> Vec<String> {
        sections
            .iter()
            .flat_map(|(repo, number, files)| {
                std::iter::repeat_n(format!("pr:{repo}#{number}"), *files)
            })
            .collect()
    }

    /// Draws the held findings and moves to the row picked in their list.
    pub(crate) fn sync(&mut self, held: &HeldPane) {
        self.mark(held.model());
        self.follow(held.picked());
    }

    /// Moves the diff to the code of the row the held list's cursor came onto.
    pub(crate) fn follow(&mut self, picked: Option<Picked<'_>>) {
        let key = picked.map(|row| (row.review.pr, row.file.to_owned(), row.lines));
        let Some(pane) = &mut self.pane else {
            self.followed = None;
            return;
        };
        if key == self.followed {
            return;
        }
        self.followed = key;
        let Some(Picked {
            review,
            file,
            lines,
        }) = picked
        else {
            return;
        };
        // lines counted on an older head would select other code
        let lines = lines
            .filter(|_| review.new_commits != Some(true))
            .and_then(|(start, end)| {
                Some(usize::try_from(start).ok()?..=usize::try_from(end).ok()?)
            });
        pane.show_code(&CodeRef {
            repo: review.slug.clone(),
            pr: Some(review.pr),
            path: file.to_owned(),
            old: false,
            lines,
        });
    }

    pub(crate) fn want(&mut self, targets: Vec<ReviewTarget>) -> Option<DiffJob> {
        let same = same_prs(&self.targets, &targets);
        let updated = |list: &[ReviewTarget]| list.first().map(|target| target.updated.clone());
        if same && !self.stale && updated(&self.targets) == updated(&targets) {
            if self.targets != targets {
                self.targets = targets;
                self.relabel();
            }
            return None;
        }
        // A pane holds a typed reply and the folds, so only another review's diff drops it.
        if !same && !shares_pr(&self.installed, &targets) {
            self.pane = None;
            self.good.clear();
            self.span = Span::default();
        }
        self.targets.clone_from(&targets);
        self.stale = false;
        self.ticket = self.ticket.wrapping_add(1);
        self.loading = self.pane.is_none() && !targets.is_empty();
        if !self.loading && self.pane.is_none() {
            self.shown = Shown::Beside;
        }
        (!targets.is_empty()).then_some(DiffJob {
            ticket: self.ticket,
            targets,
            span: self.span,
        })
    }

    pub(crate) fn scope(&self) -> Option<String> {
        let narrowed = self.targets.iter().find(|target| target.since.is_some())?;
        let only = if self.targets.len() > 1 {
            format!("#{}: ", narrowed.number)
        } else {
            String::new()
        };
        Some(match self.span {
            Span::Whole => "whole diff".to_owned(),
            Span::SinceApproval => format!("{only}changes since your review"),
        })
    }

    pub(crate) const fn stale(&mut self) {
        self.stale = !self.loading;
    }

    fn head(&self, repo: &str, number: u64) -> Option<PrHead> {
        self.targets
            .iter()
            .find(|target| target.repo == repo && target.number == number)
            .map(head_of)
    }

    fn relabel(&mut self) {
        let Some(pane) = &self.pane else {
            return;
        };
        let mut repos = pane.state().repos().to_vec();
        for section in &mut repos {
            let number = section.head.as_ref().map(|head| head.number);
            if let Some(head) = number.and_then(|number| self.head(&section.name, number)) {
                section.head = Some(head);
            }
        }
        if let Some(pane) = &mut self.pane {
            pane.set_repos(repos);
        }
    }

    pub(crate) fn install(&mut self, loaded: ReadDiffs, theme: Theme) -> bool {
        if loaded.ticket != self.ticket {
            return false;
        }
        self.loading = false;
        self.installed.clone_from(&self.targets);
        let mut files = Vec::new();
        let mut focus = Vec::new();
        let mut repos = Vec::new();
        let mut read = Vec::new();
        let mut sections = Vec::new();
        let mut threads = Vec::new();
        let mut thread_repos = Vec::new();
        for (target, found, said) in loaded.reads {
            let key = threads_key(&target);
            let mut short = shortfall(&said);
            threads.extend(
                said.into_iter()
                    .flat_map(|said| said.threads)
                    .map(|thread| Thread {
                        repo: key.clone(),
                        thread,
                    }),
            );
            let mut parts = self.or_last_good(path_of(&target, self.span), found);
            if parts.is_empty() && short.is_some() {
                parts.push((String::new(), None, None));
            }
            for (diff, notes, error) in parts {
                let (parsed, error) = match parse_diff(&diff) {
                    Ok(parsed) => (parsed, error),
                    Err(failed) => (Vec::new(), Some(failed.to_string())),
                };
                focus.extend(focus_of(&parsed, notes));
                read.push((diff, error.clone()));
                sections.push((target.repo.clone(), target.number, parsed.len()));
                thread_repos.extend(std::iter::repeat_n(key.clone(), parsed.len()));
                let error = both(error, short.take());
                repos.push(RepoSection {
                    name: target.repo.clone(),
                    error,
                    files: parsed.len(),
                    head: self
                        .head(&target.repo, target.number)
                        .or_else(|| Some(head_of(&target))),
                    index: None,
                });
                files.extend(parsed);
            }
        }
        if repos.is_empty() {
            self.pane = None;
            self.shown = Shown::Beside;
            return true;
        }
        let unchanged = self.pane.is_some() && self.read == read;
        let pane = self.pane.get_or_insert_with(|| {
            DiffPane::new(Vec::new(), theme, pane_config())
                .read_only()
                .commenting()
        });
        if !unchanged {
            // the lines picked may only be in this read
            self.followed = None;
            pane.expect_repos(&repos);
            pane.refresh_in_place(files, focus);
        }
        pane.set_repos(repos);
        self.pending = threads.iter().fold(HashMap::new(), |mut counts, item| {
            let here = item
                .thread
                .comments
                .iter()
                .filter(|comment| comment.pending);
            let count: &mut usize = counts.entry(item.repo.to_ascii_lowercase()).or_default();
            *count = count.saturating_add(here.count());
            counts
        });
        pane.set_viewed(Self::file_reviews(&sections), self.viewed.clone());
        pane.set_threads(Threads::new(threads, thread_repos));
        self.read = read;
        self.sections = sections;
        true
    }

    /// A failed read keeps what the last good one showed, under the new error.
    fn or_last_good(&mut self, path: String, found: Result<DiffView, String>) -> Vec<Part> {
        let parts: Vec<Part> = match found {
            Ok(view) => view
                .repos
                .into_iter()
                .map(|repo| (repo.diff, repo.notes, repo.error))
                .collect(),
            Err(error) => vec![(String::new(), None, Some(error))],
        };
        let failed = parts
            .iter()
            .find_map(|(diff, _, error)| error.clone().filter(|_| diff.is_empty()));
        let Some(error) = failed else {
            self.good.insert(path, parts.clone());
            return parts;
        };
        let Some(mut held) = self.good.get(&path).cloned() else {
            return parts;
        };
        if let Some(first) = held.first_mut() {
            first.2 = Some(error);
        }
        held
    }

    pub(crate) fn mark(&mut self, review: Option<&HeldReview>) {
        let findings = findings_of(review, &self.sections);
        if let Some(pane) = &mut self.pane {
            pane.set_findings(findings);
        }
    }

    /// The file and line under the diff's cursor, with the PR named when the change has several.
    pub(crate) fn place(&self) -> Option<(String, Option<u64>)> {
        let state = self.pane.as_ref()?.state();
        let (file, line) = state.cursor_target()?;
        let path = &state.files().get(file)?.path;
        let section = self.section_of(file);
        let named = section.filter(|_| self.targets.len() > 1).map_or_else(
            || path.clone(),
            |(repo, number, _)| format!("{repo}#{number} {path}"),
        );

        Some((named, line.and_then(|line| u64::try_from(line).ok())))
    }

    /// The line a comment on `review`'s PR would go on; none on another PR of the change or a file.
    pub(crate) fn spot(&self, review: &HeldReview) -> Option<Spot> {
        let state = self.pane.as_ref()?.state();
        let (file, line) = state.cursor_target()?;
        let path = &state.files().get(file)?.path;
        let (repo, number, _) = self.section_of(file)?;
        if *number != review.pr || !repo.eq_ignore_ascii_case(&review.slug) {
            return None;
        }
        let thread = state.thread_at_cursor().map(|found| &found.thread);
        let left = thread.map_or_else(|| state.on_removed(), |thread| thread.old);
        // Removed lines of the diff since an approval count from that commit, not from the PR's base.
        let since = self.span == Span::SinceApproval
            && self.targets.iter().any(|target| {
                target.repo == *repo && target.number == *number && target.since.is_some()
            });
        if left && since {
            return None;
        }
        let quote = thread
            .and_then(|thread| thread.comments.first())
            .and_then(|comment| comment.body.lines().next())
            .map(str::to_owned);

        Some(Spot {
            file: path.clone(),
            line: u64::try_from(line?).ok()?,
            left,
            quote,
        })
    }

    /// The PR's part of the diff that holds file `file`.
    fn section_of(&self, file: usize) -> Option<&(String, u64, usize)> {
        let mut left = file;

        self.sections.iter().find(|(_, _, files)| {
            let here = left < *files;
            left = left.saturating_sub(*files);
            here
        })
    }

    pub(crate) const fn pane(&mut self) -> Option<&mut DiffPane> {
        self.pane.as_mut()
    }

    pub(crate) const fn status(&self) -> &'static str {
        if self.loading {
            "Reading the diff\u{2026}"
        } else if self.targets.is_empty() {
            "No review selected"
        } else {
            "No open PRs in this review"
        }
    }

    pub(crate) fn full(&self) -> bool {
        self.shown != Shown::Beside
    }

    pub(crate) fn toggle_full(&mut self) {
        if self.writing() {
            return;
        }
        self.shown = if self.full() {
            Shown::Beside
        } else {
            Shown::Full
        };
    }

    pub(crate) const fn toggle_span(&mut self) {
        self.span = match self.span {
            Span::SinceApproval => Span::Whole,
            Span::Whole => Span::SinceApproval,
        };
        self.stale = true;
    }

    pub(crate) fn set_theme(&mut self, theme: Theme) {
        if let Some(pane) = &mut self.pane {
            pane.set_theme(theme);
        }
    }

    pub(crate) fn key(&mut self, key: &Key) -> (bool, Option<String>) {
        if self.writing()
            && let Some(pane) = &mut self.pane
        {
            pane.key(key);
            return (true, self.take_copy());
        }
        let toggles = key.modifiers == Modifiers::SHIFT && key.name == "d";
        if key.modifiers == Modifiers::NONE && key.name == "b" && self.scope().is_some() {
            self.toggle_span();
            return (true, None);
        }
        if !self.full() {
            let plain = matches!(key.name.as_str(), "h" | "p") && key.modifiers == Modifiers::NONE;
            let viewing =
                matches!(key.name.as_str(), "v" | "l") && key.modifiers == Modifiers::SHIFT;
            if (plain || viewing)
                && let Some(pane) = &mut self.pane
            {
                pane.key(key);
                return (true, self.take_copy());
            }
            if toggles && self.pane.is_some() {
                self.shown = Shown::Full;
            }
            return (self.full(), None);
        }
        if toggles {
            self.shown = Shown::Beside;
            return (true, None);
        }
        let Some(pane) = &mut self.pane else {
            return (false, None);
        };
        let mut used = pane.key(key) == KeyOutcome::Consumed;
        if !used && key.modifiers == Modifiers::NONE && key.name == "escape" {
            self.shown = Shown::Beside;
            used = true;
        }
        let copied = self.take_copy();
        (used, copied)
    }

    /// A key for the diff, or for the held pane the full diff covers. The keys the diff leaves
    /// unused never reach the review list behind it.
    pub(crate) fn route(&mut self, key: &Key, held: &mut HeldPane) -> (bool, Option<String>) {
        let chord =
            key.modifiers.contains(Modifiers::CTRL) || key.modifiers.contains(Modifiers::ALT);
        let covering = self.full() && !self.writing() && !chord;
        let listing = self.pane.as_ref().and_then(DiffPane::listing).is_some();
        let escape = key.modifiers == Modifiers::NONE && key.name == "escape";
        if covering && !listing && held.holds_keys() && held.key(key) == KeyOutcome::Consumed {
            self.shown = if escape && !held.holds_keys() {
                Shown::Full
            } else {
                Shown::OverHeld
            };
            return (true, None);
        }
        if covering && !listing && escape && self.beneath(held) {
            self.shown = Shown::Full;
            return (true, None);
        }
        let (used, copied) = self.key(key);
        if used || !covering {
            return (used, copied);
        }
        if held.key(key) == KeyOutcome::Consumed {
            self.shown = Shown::OverHeld;
        }
        (true, None)
    }

    /// Whether the held pane is drawn under the full diff. One that has the keys always is, so
    /// that no key confirms a choice out of sight.
    pub(crate) fn beneath(&self, held: &HeldPane) -> bool {
        self.shown == Shown::OverHeld || self.full() && (held.holds_keys() || held.refused())
    }

    pub(crate) fn writing(&self) -> bool {
        self.full() && self.pane.as_ref().is_some_and(DiffPane::writing)
    }

    pub(crate) fn write(&mut self, name: &str, typed: Option<&str>) {
        if let Some(pane) = &mut self.pane {
            pane.write(name, typed);
        }
        self.take_copy();
    }

    pub(crate) fn wrote(&mut self, replied: Option<&str>) {
        if let (Some(thread), Some(pane)) = (replied, &mut self.pane) {
            pane.replied(thread);
        }
        self.stale();
    }

    pub(crate) fn pending_comments(&self, slug: &str, number: u64) -> usize {
        let key = format!("{slug}#{number}").to_ascii_lowercase();
        self.pending.get(&key).copied().unwrap_or_default()
    }

    pub(crate) const fn take_post(&mut self) -> Option<Post> {
        self.post.take()
    }

    /// A write to the pending review ended: the box takes the answer and the diff is read again.
    pub(crate) fn posted(&mut self, saving: bool, sent: Result<(), ()>) {
        if let (true, Some(pane)) = (saving, &mut self.pane) {
            pane.saved(sent.is_ok());
        }
        if sent.is_ok() {
            self.stale();
        }
    }

    /// A change to the pending review: a draft is sent as is, a submit is asked about first.
    fn take_pending(&mut self, effect: Effect) {
        match effect {
            Effect::PendingSave {
                about,
                path,
                line,
                start,
                start_left,
                left,
                id,
                body,
            } => {
                let call = self.save(
                    &about,
                    &NewComment {
                        path: &path,
                        line,
                        start,
                        start_left,
                        left,
                        id: id.as_deref(),
                        body: &body,
                    },
                );
                self.post = Some(Post { call, saving: true });
            }
            Effect::PendingDiscard { about, id } => {
                let call = self
                    .target(&about)
                    .map(|target| ActionCall::pending_discard(&target.repo, target.number, &id))
                    .ok_or_else(|| "the PR is no longer shown".to_owned());
                self.post = Some(Post {
                    call,
                    saving: false,
                });
            }
            Effect::PendingSubmit {
                about,
                event,
                count,
            } => {
                self.ask = self.target(&about).map(|target| {
                    let (word, confirm, body) = submit_words(event);
                    Ask {
                        title: "Submit review to GitHub?",
                        confirm,
                        call: ActionCall::pending_submit(&target.repo, target.number, word, body),
                        said: format!("{about}: {confirm}, pending comments: {count}"),
                        replying: None,
                    }
                });
            }
            Effect::None
            | Effect::Copy(_)
            | Effect::FullDiff
            | Effect::Layout(_)
            | Effect::Patch { .. }
            | Effect::Scope(_)
            | Effect::Send { .. }
            | Effect::Turn(_)
            | Effect::Follow
            | Effect::Reload
            | Effect::Edit { .. }
            | Effect::ThreadReply { .. }
            | Effect::ThreadResolve { .. }
            | Effect::Viewed { .. } => {}
        }
    }

    fn target(&self, about: &str) -> Option<&ReviewTarget> {
        self.installed
            .iter()
            .find(|target| threads_key(target) == about)
    }

    fn save(&self, about: &str, comment: &NewComment<'_>) -> Result<ActionCall, String> {
        let target = self.target(about).ok_or("the PR is no longer shown")?;
        let (repo, number) = (&target.repo, target.number);
        if let Some(id) = comment.id {
            return Ok(ActionCall::pending_edit(repo, number, id, comment.body));
        }
        // Removed lines of the diff since an approval count from that commit, not from the PR's base.
        let removed = comment.left || comment.start.is_some() && comment.start_left;
        if removed && self.span == Span::SinceApproval && target.since.is_some() {
            return Err("Read the whole diff to comment on a removed line".to_owned());
        }

        Ok(ActionCall::pending_add(
            repo,
            number,
            target.head.as_deref(),
            &PendingLines {
                file: comment.path,
                line: comment.line,
                start: comment.start,
                start_left: comment.start_left,
                left: comment.left,
            },
            comment.body,
        ))
    }

    pub(crate) const fn take_ask(&mut self) -> Option<Ask> {
        self.ask.take()
    }

    pub(crate) fn pick(&mut self, pick: Pick) -> Option<String> {
        if let Some(pane) = &mut self.pane {
            pane.pick(pick);
        }
        if !self.full() && self.pane.as_ref().is_some_and(DiffPane::writing) {
            self.shown = Shown::Full;
        }
        self.take_copy()
    }

    /// The layout picked in the pane since the last call, for the shell to keep.
    pub(crate) const fn take_layout(&mut self) -> Option<Mode> {
        self.layout.take()
    }

    fn take_copy(&mut self) -> Option<String> {
        let effects = self.pane.as_mut()?.take_effects();
        effects
            .into_iter()
            .fold(None, |copied, effect| match effect {
                Effect::Copy(text) => Some(text),
                Effect::FullDiff => {
                    self.toggle_full();
                    copied
                }
                Effect::Layout(mode) => {
                    self.layout = Some(mode);
                    copied
                }
                Effect::None
                | Effect::Patch { .. }
                | Effect::Scope(_)
                | Effect::Send { .. }
                | Effect::Turn(_)
                | Effect::Follow
                | Effect::Reload
                | Effect::Edit { .. } => copied,
                Effect::Viewed { review, seen } => {
                    if let Some(root) = &self.kept {
                        viewed_file::keep(root, &review, seen.clone());
                    }
                    self.viewed.insert(review, seen);
                    copied
                }
                Effect::ThreadReply {
                    thread,
                    about,
                    body,
                } => {
                    self.ask = Some(Ask {
                        title: "Post reply to GitHub?",
                        confirm: "Post reply",
                        call: ActionCall::thread_reply(&thread, &body),
                        said: format!("{about}: {body}"),
                        replying: Some(thread),
                    });
                    copied
                }
                pending @ (Effect::PendingSave { .. }
                | Effect::PendingDiscard { .. }
                | Effect::PendingSubmit { .. }) => {
                    self.take_pending(pending);
                    copied
                }
                Effect::ThreadResolve { thread, about } => {
                    self.ask = Some(Ask {
                        title: "Resolve thread on GitHub?",
                        confirm: "Resolve",
                        call: ActionCall::thread_resolve(&thread),
                        said: about,
                        replying: None,
                    });
                    copied
                }
            })
    }
}

/// The action's word, the confirm button and the overall comment of a submit.
const fn submit_words(event: Event) -> (&'static str, &'static str, &'static str) {
    match event {
        Event::Comment => ("comment", "Submit comment", ""),
        Event::Approve => ("approve", "Approve", ""),
        // GitHub refuses a request for changes with no overall comment.
        Event::RequestChanges => ("request-changes", "Request changes", "See the comments."),
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::Token;
    use ob_gui_diff::{ListRow, head_parts};
    use ob_proto::gui::HeldFinding;
    use pretty_assertions::assert_eq;

    use super::*;

    const DIFF: &str = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-a\n+b\n";

    fn target(repo: &str, number: u64, order: u32) -> ReviewTarget {
        ReviewTarget {
            repo: repo.to_owned(),
            number,
            order: Some(order),
            ci: Some(("CI passed".to_owned(), Token::StatusDone)),
            updated: String::new(),
            since: None,
            head: None,
        }
    }

    fn view(body: &str) -> Result<DiffView, String> {
        serde_json::from_str(body).map_err(|error| error.to_string())
    }

    fn open(repo: &str) -> Result<DiffView, String> {
        view(&serde_json::json!({ "repos": [{ "repo": repo, "diff": DIFF }] }).to_string())
    }

    fn headers(diff: &mut ReviewDiff) -> Vec<String> {
        let rows = diff.pane().map(|pane| pane.state().listed());
        rows.into_iter()
            .flatten()
            .filter_map(|row| match row {
                ListRow::Repo { name, head, .. } => Some(
                    head_parts(&name, head.as_ref())
                        .into_iter()
                        .map(|(_, text)| text)
                        .collect::<Vec<_>>()
                        .join(" "),
                ),
                ListRow::File { .. } => None,
            })
            .collect()
    }

    #[test]
    fn held_findings_mark_only_their_own_pr_and_no_line_once_it_moved() {
        let path = "src/a.ts";
        let sections = [
            ("acme/web".to_owned(), 7, 1),
            ("acme/app".to_owned(), 9, 1),
            ("Acme/App".to_owned(), 7, 1),
        ];
        let mut review: HeldReview = serde_json::from_str(include_str!(
            "../../../proto/fixtures/gui/gui-held.full.json"
        ))
        .expect("fixture");
        let marked = |review: &HeldReview| {
            let findings = findings_of(Some(review), &sections);
            [0, 1, 2].map(|file| findings.on_line(file, path, 3).is_some())
        };

        let moved = marked(&review);
        review.new_commits = Some(false);

        assert_eq!(
            (moved, marked(&review)),
            ([false, false, false], [false, false, true])
        );
    }

    #[test]
    fn a_held_finding_and_a_draft_are_cards_that_name_their_rows() {
        let review: HeldReview = serde_json::from_str(include_str!(
            "../../../proto/fixtures/gui/gui-held.full.json"
        ))
        .expect("fixture");
        let findings = findings_of(Some(&review), &[]);
        let cards: Vec<_> = (0..4)
            .filter_map(|at| findings.card(at))
            .map(|card| (card.id, card.send))
            .collect();

        assert_eq!(
            cards,
            [
                (CardId::Finding(0), true),
                (CardId::Finding(1), false),
                (CardId::Draft(1), true),
                (CardId::Draft(2), true),
            ]
        );
    }

    #[test]
    fn each_open_pr_is_headed_in_order_and_a_closed_one_is_left_out() {
        let targets = vec![
            target("acme/api", 1, 1),
            target("acme/old", 2, 2),
            target("acme/web", 3, 3),
        ];
        let mut diff = ReviewDiff::default();
        let job = diff.want(targets.clone()).expect("a new selection is read");
        let reads = targets
            .into_iter()
            .zip([
                open("acme/api"),
                view(r#"{"repos":[]}"#),
                Err("down".to_owned()),
            ])
            .zip([
                Ok(PrThreads::default()),
                Ok(PrThreads::default()),
                Ok(PrThreads::default()),
            ])
            .map(|((target, found), threads)| (target, found, threads))
            .collect();

        let loaded = ReadDiffs {
            ticket: job.ticket,
            reads,
        };
        assert!(diff.install(loaded, Theme::darcula()));

        assert_eq!(
            headers(&mut diff),
            ["1 acme/api #1 CI passed", "3 acme/web #3 CI passed"]
        );
    }

    #[test]
    fn a_failed_reread_keeps_the_files_it_showed_and_says_why() {
        let mut diff = ReviewDiff::default();
        shown(&mut diff, vec![target("acme/api", 1, 1)]);
        diff.stale();
        let job = diff
            .want(vec![target("acme/api", 1, 1)])
            .expect("a second read");

        assert!(diff.install(
            ReadDiffs {
                ticket: job.ticket,
                reads: vec![(
                    target("acme/api", 1, 1),
                    Err("down".to_owned()),
                    Ok(PrThreads::default()),
                )],
            },
            Theme::darcula()
        ));
        let pane = diff.pane().expect("a diff");

        assert_eq!(
            (
                pane.state().files().len(),
                pane.state().repos()[0].error.as_deref()
            ),
            (1, Some("down"))
        );
    }

    #[test]
    fn a_failed_thread_read_is_said_beside_a_failed_diff_read() {
        let mut diff = ReviewDiff::default();
        let job = diff
            .want(vec![target("acme/api", 1, 1)])
            .expect("a selection");
        assert!(diff.install(
            ReadDiffs {
                ticket: job.ticket,
                reads: vec![(
                    target("acme/api", 1, 1),
                    Err("no diff".to_owned()),
                    Err("no threads".to_owned()),
                )],
            },
            Theme::darcula()
        ));
        let pane = diff.pane().expect("a heading");
        let said: Vec<_> = pane
            .state()
            .listed()
            .into_iter()
            .filter_map(|row| match row {
                ListRow::Repo { error, .. } => error,
                ListRow::File { .. } => None,
            })
            .collect();
        assert_eq!(said, ["no diff \u{b7} Threads: no threads"]);
    }

    #[test]
    fn a_read_of_a_left_selection_is_dropped_and_an_unchanged_one_is_not_reread() {
        let mut diff = ReviewDiff::default();
        let left = diff
            .want(vec![target("acme/api", 1, 1)])
            .expect("the first selection");
        assert!(diff.want(vec![target("acme/web", 3, 1)]).is_some());
        assert!(diff.want(vec![target("acme/web", 3, 1)]).is_none());

        let late = ReadDiffs {
            ticket: left.ticket,
            reads: vec![(
                target("acme/api", 1, 1),
                open("acme/api"),
                Ok(PrThreads::default()),
            )],
        };

        assert_eq!(
            (diff.install(late, Theme::darcula()), diff.pane().is_some()),
            (false, false)
        );
    }

    fn shown(diff: &mut ReviewDiff, targets: Vec<ReviewTarget>) {
        let job = diff.want(targets.clone()).expect("a read is due");
        let reads = targets
            .into_iter()
            .map(|target| {
                let found = open(&target.repo);
                (target, found, Ok(PrThreads::default()))
            })
            .collect();
        let loaded = ReadDiffs {
            ticket: job.ticket,
            reads,
        };
        assert!(diff.install(loaded, Theme::darcula()));
    }

    #[test]
    fn a_ci_change_relabels_in_place_and_a_reload_reads_again() {
        let mut diff = ReviewDiff::default();
        shown(&mut diff, vec![target("acme/api", 1, 1)]);
        let mut failed = target("acme/api", 1, 1);
        failed.ci = Some(("CI failed".to_owned(), Token::StatusFailed));

        assert!(diff.want(vec![failed.clone()]).is_none());
        assert_eq!(headers(&mut diff), ["1 acme/api #1 CI failed"]);

        diff.stale();
        assert!(diff.want(vec![failed]).is_some());
        assert!(diff.pane().is_some());
    }

    #[test]
    fn threads_sit_on_their_own_pr_and_h_hides_them() {
        let mut diff = ReviewDiff::default();
        let targets = vec![target("acme/api", 1, 1), target("acme/web", 3, 2)];
        let job = diff.want(targets.clone()).expect("a read is due");
        let said: PrThreads = serde_json::from_str(include_str!(
            "../../../proto/fixtures/gui/gui-pr-threads.full.json"
        ))
        .expect("fixture");
        let reads = targets
            .into_iter()
            .zip([Ok(PrThreads::default()), Ok(said)])
            .map(|(target, threads)| {
                let found = open(&target.repo);
                (target, found, threads)
            })
            .collect();

        assert!(diff.install(
            ReadDiffs {
                ticket: job.ticket,
                reads,
            },
            Theme::darcula()
        ));
        let pane = diff.pane().expect("a read diff");
        let shown = pane.state().layout().len();
        pane.pick(Pick::Threads);
        let hidden = pane.state().layout().len();

        assert_eq!((shown - hidden, pane.state().threads_hidden()), (6, true));
    }

    #[test]
    fn p_shows_item_names_while_the_diff_is_beside_the_list() {
        let mut diff = ReviewDiff::default();
        shown(&mut diff, vec![target("acme/api", 1, 1)]);

        diff.key(&Key {
            name: "p".to_owned(),
            modifiers: Modifiers::NONE,
        });

        let on = diff.pane().map(|pane| pane.state().item_names());
        assert_eq!(on, Some(true));
    }

    #[test]
    fn escape_closes_the_file_list_before_the_full_diff() {
        let press = |name: &str, modifiers| Key {
            name: name.to_owned(),
            modifiers,
        };
        let mut diff = ReviewDiff::default();
        shown(&mut diff, vec![target("acme/api", 1, 1)]);
        diff.key(&press("d", Modifiers::SHIFT));
        diff.key(&press("l", Modifiers::NONE));

        diff.key(&press("escape", Modifiers::NONE));
        assert!(diff.full());
        diff.key(&press("escape", Modifiers::NONE));
        assert!(!diff.full());
    }

    #[test]
    fn a_reapproval_reads_only_what_is_new_until_b_asks_for_the_whole_diff() {
        let mut narrowed = target("acme/api", 1, 1);
        narrowed.since = Some("ab12".to_owned());
        let toggle = Key {
            name: "b".to_owned(),
            modifiers: Modifiers::NONE,
        };
        let mut diff = ReviewDiff::default();
        assert_eq!(
            threads_path(&narrowed, Span::SinceApproval),
            "/view/pr-threads?repo=acme/api&number=1&since=ab12"
        );
        let asked = |job: DiffJob| path_of(&job.targets[0], job.span);
        let first = diff.want(vec![narrowed.clone()]).map(asked);

        diff.key(&toggle);
        let second = diff.want(vec![narrowed]).map(asked);

        assert_eq!(
            (first.as_deref(), second.as_deref()),
            (
                Some("/view/pr-diff?repo=acme/api&number=1&since=ab12"),
                Some("/view/pr-diff?repo=acme/api&number=1")
            )
        );
    }

    #[test]
    fn the_place_names_the_file_under_the_cursor_and_its_pr_in_a_change() {
        let mut one = ReviewDiff::default();
        shown(&mut one, vec![target("acme/api", 1, 1)]);
        let mut two = ReviewDiff::default();
        shown(
            &mut two,
            vec![target("acme/api", 1, 1), target("acme/web", 3, 2)],
        );

        assert_eq!(
            (one.place(), two.place().map(|(file, _)| file)),
            (
                Some(("a.rs".to_owned(), None)),
                Some("acme/api#1 a.rs".to_owned())
            )
        );
    }

    struct Served;

    impl ob_gui_views::Fetch for Served {
        fn get(&self, _path: &str) -> Result<String, ob_gui_views::FetchError> {
            Ok(include_str!("../../../proto/fixtures/gui/gui-held.full.json").to_owned())
        }
    }

    fn held_review() -> HeldPane {
        let mut held = HeldPane::default();
        held.want(Some("app-review-7"));
        held.apply("app-review-7", &Served);
        held
    }

    fn bare(name: &str) -> Key {
        Key {
            name: name.to_owned(),
            modifiers: Modifiers::NONE,
        }
    }

    fn shifted(name: &str) -> Key {
        Key {
            name: name.to_owned(),
            modifiers: Modifiers::SHIFT,
        }
    }

    #[test]
    fn the_full_diff_passes_finish_ask_and_findings_keys_to_the_held_pane() {
        let mut diff = ReviewDiff::default();
        shown(&mut diff, vec![target("acme/api", 1, 1)]);
        diff.key(&shifted("d"));

        let reached = [shifted("f"), bare("/"), bare("f")].map(|key| {
            let mut held = held_review();
            let (used, _) = diff.route(&key, &mut held);
            (used, held.holds_keys(), held.asking(), diff.full())
        });

        assert_eq!(
            reached,
            [
                (true, true, false, true),
                (true, false, true, true),
                (true, true, false, true)
            ]
        );
    }

    #[test]
    fn escape_leaves_the_findings_before_it_closes_the_full_diff() {
        let mut diff = ReviewDiff::default();
        let mut held = held_review();
        shown(&mut diff, vec![target("acme/api", 1, 1)]);
        diff.key(&shifted("d"));
        diff.route(&bare("f"), &mut held);

        diff.route(&bare("escape"), &mut held);
        let first = (held.holds_keys(), diff.full());
        diff.route(&bare("escape"), &mut held);

        assert_eq!((first, diff.full()), ((false, true), false));
    }

    #[test]
    fn the_held_pane_stays_under_the_full_diff_until_escape() {
        let mut diff = ReviewDiff::default();
        let mut held = held_review();
        shown(&mut diff, vec![target("acme/api", 1, 1)]);
        diff.key(&shifted("d"));

        diff.route(&bare("/"), &mut held);
        held.write("escape", None);
        let asked = diff.beneath(&held);
        diff.route(&bare("escape"), &mut held);

        assert_eq!(
            (asked, diff.beneath(&held), diff.full()),
            (true, false, true)
        );
    }

    #[test]
    fn a_held_choice_is_never_out_of_sight_in_the_full_diff() {
        let mut diff = ReviewDiff::default();
        let mut held = held_review();
        shown(&mut diff, vec![target("acme/api", 1, 1)]);
        held.key(&shifted("f"));

        diff.route(&shifted("d"), &mut held);

        assert_eq!(
            (held.holds_keys(), diff.full(), diff.beneath(&held)),
            (true, true, true)
        );
    }

    #[test]
    fn a_reply_is_dropped_when_the_shown_prs_leave_before_the_next_read_lands() {
        let mut diff = ReviewDiff::default();
        let one = target("acme/api", 1, 1);
        shown(&mut diff, vec![one.clone()]);
        let other = target("acme/web", 3, 2);

        diff.want(vec![one, other.clone()]);
        let grown = diff.pane().is_some();
        diff.want(vec![other]);

        assert_eq!((grown, diff.pane().is_some()), (true, false));
    }

    #[test]
    fn a_typed_reply_survives_a_change_to_the_pr_set() {
        let mut diff = ReviewDiff::default();
        let one = target("acme/api", 1, 1);
        let job = diff.want(vec![one.clone()]).expect("a read is due");
        let fixture = include_str!("../../../proto/fixtures/gui/gui-pr-threads.full.json");
        let said: PrThreads = serde_json::from_str(
            &fixture
                .replace("src/app.ts", "a.rs")
                .replace("\"line\": 12", "\"line\": 1"),
        )
        .expect("fixture");
        assert!(diff.install(
            ReadDiffs {
                ticket: job.ticket,
                reads: vec![(one.clone(), open("acme/api"), Ok(said))],
            },
            Theme::darcula()
        ));
        diff.key(&shifted("d"));
        for _ in 0..20 {
            if diff.pane().is_some_and(|pane| pane.state().on_thread()) {
                break;
            }
            diff.key(&bare("j"));
        }
        diff.key(&shifted("d"));
        diff.pick(Pick::Command(ob_gui_diff_gpui::Command::Reply));
        diff.write("o", Some("o"));
        diff.toggle_full();
        assert!(diff.writing(), "the picked reply left the full diff");
        let mut narrowed = one;
        narrowed.since = Some("ab12".to_owned());

        diff.want(vec![narrowed.clone()]);
        let since = diff.writing();
        diff.want(vec![narrowed, target("acme/web", 3, 2)]);
        let grown = diff.writing();
        diff.want(vec![target("acme/cli", 9, 1)]);

        assert_eq!((since, grown, diff.writing()), (true, true, false));
    }

    #[test]
    fn picking_a_held_finding_shows_its_code() {
        let cases = [
            ("src/a.ts", 3, false, true, None),
            // counted on an older head
            ("src/a.ts", 3, true, false, None),
            (
                "src/gone.ts",
                3,
                false,
                false,
                Some("src/gone.ts is outside this diff"),
            ),
            (
                "src/a.ts",
                40,
                false,
                false,
                Some("src/a.ts:40 is outside this diff"),
            ),
        ];
        for (file, line, new_commits, selected, missed) in cases {
            picks((file, line, new_commits, selected, missed));
        }
    }

    #[test]
    fn a_newer_read_shows_the_picked_finding_it_now_holds() {
        let mut review: HeldReview = serde_json::from_str(include_str!(
            "../../../proto/fixtures/gui/gui-held.full.json"
        ))
        .expect("fixture");
        review.new_commits = Some(false);
        let mut found = review.held.as_ref().expect("held").findings[0].clone();
        "src/a.ts".clone_into(&mut found.file);
        found.line = 40;
        let mut diff = ReviewDiff::default();
        let pr = target("acme/app", 7, 1);

        let seen = [2, 39].map(|start| {
            diff.stale();
            let job = diff.want(vec![pr.clone()]).expect("a read is due");
            let patch = format!(
                "diff --git a/src/a.ts b/src/a.ts\n--- a/src/a.ts\n+++ b/src/a.ts\n\
                 @@ -{start},2 +{start},3 @@\n two\n+three\n four\n"
            );
            let part = serde_json::json!({ "repos": [{ "repo": "acme/app", "diff": patch }] });
            let reads = vec![(
                pr.clone(),
                view(&part.to_string()),
                Ok(PrThreads::default()),
            )];
            diff.install(
                ReadDiffs {
                    ticket: job.ticket,
                    reads,
                },
                Theme::darcula(),
            );
            diff.follow(Some(row(&review, &found)));
            let pane = diff.pane().expect("pane");
            pane.state().selection().is_some()
        });

        assert_eq!(seen, [false, true]);
    }

    fn row<'a>(review: &'a HeldReview, found: &'a HeldFinding) -> Picked<'a> {
        Picked {
            review,
            file: &found.file,
            lines: Some((found.line, found.line)),
        }
    }

    fn picks(case: (&str, u64, bool, bool, Option<&str>)) {
        let (file, line, new_commits, selected, missed) = case;
        let mut review: HeldReview = serde_json::from_str(include_str!(
            "../../../proto/fixtures/gui/gui-held.full.json"
        ))
        .expect("fixture");
        review.new_commits = Some(new_commits);
        let mut found = review.held.as_ref().expect("held").findings[0].clone();
        (found.file, found.line) = (file.to_owned(), line);
        let mut diff = ReviewDiff::default();
        let pr = target("acme/app", 7, 1);
        let job = diff.want(vec![pr.clone()]).expect("a read is due");
        let patch = "diff --git a/src/a.ts b/src/a.ts\n--- a/src/a.ts\n+++ b/src/a.ts\n\
                     @@ -2,2 +2,3 @@\n two\n+three\n four\n";
        let part = serde_json::json!({ "repos": [{ "repo": "acme/app", "diff": patch }] });
        let reads = vec![(pr, view(&part.to_string()), Ok(PrThreads::default()))];
        assert!(diff.install(
            ReadDiffs {
                ticket: job.ticket,
                reads
            },
            Theme::darcula()
        ));

        diff.follow(Some(row(&review, &found)));

        let pane = diff.pane().expect("pane");
        assert_eq!(
            (pane.state().selection().is_some(), pane.missed()),
            (selected, missed)
        );
    }

    #[test]
    fn the_full_diff_opens_only_over_a_read_one() {
        let key = Key {
            name: "d".to_owned(),
            modifiers: Modifiers::SHIFT,
        };
        let mut diff = ReviewDiff::default();

        assert_eq!(diff.key(&key), (false, None));
    }
}
