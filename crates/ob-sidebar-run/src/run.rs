//! `overbridge sidebar`: the pane of one tab, its readers wired to the files and the multiplexer (`createReaders` and `sidebar` of `src/sidebar.ts`).

use std::cell::RefCell;
use std::io::{IsTerminal as _, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_cli::Env;
use ob_fs::SystemPace;
use ob_fs::inbox::{Notice, push};
use ob_git::{CliGit, GitRead as _, RepoSpec};
use ob_mux::Mux;
use ob_mux::config::MuxSection;
use ob_proc::tree::{is_orchestration_tab, runs_agent};
use ob_proto::state::review_approved;
use ob_section::Section as _;
use ob_sidebar::{Layout, OrchestrationTab, QueueView};
use ob_view::read::pid_alive;
use serde_json::Value;

use crate::actions::{MuxActions, Site};
use crate::agent_cards::AgentCards;
use crate::app::App;
use crate::bindings::{Facts, MuxBindings, own_item};
use crate::bound_keys::{BindingSource, Reads as BoundReads, bound_keys, has_bindings_block};
use crate::card_facts::{CardFactsReader, Inputs as CardFactsInputs, head_sha};
use crate::cards::{CardFeed, view_reader};
use crate::config::RootConfig;
use crate::decorators::{Decorators, Wiring as DecoratorWiring};
use crate::diff_seed::DiffSeeder;
use crate::digits::Digits;
use crate::drawing::{Drawing, Reads as DrawReads};
use crate::errors::ErrorHint;
use crate::extras::{Around, RootExtras};
use crate::facts::{Claim, GitFacts};
use crate::git_reads::{base_branch, head_time, registered_branch, stack_layers};
use crate::judge::{Reads as JudgeReads, RootJudge};
use crate::listing::{Inputs as ListingInputs, Listing};
use crate::polling::Polling;
use crate::presence::{Ping, Presence, in_background};
use crate::queue::QueueRead;
use crate::reap_marks::read_reap_marks;
use crate::root_cards::RootCards;
use crate::settings::pace_of;
use crate::silence::Silence;
use crate::source::{Reach as SourceReach, StateSource};
use crate::stage_notes::StageNotes;
use crate::tab_badges::{BadgeSources, TabBadges, Waiting};
use crate::tabs::MuxTabs;
use crate::throttle::Throttle;
use crate::tool_calls::ToolCallCache;
use crate::views::{Reach as ViewReach, Views};
use crate::wake;
use crate::world::{Parts, Sidebar};

/// The commands this module answers.
pub const ROUTES: &[&[&str]] = &[&["sidebar"]];

/// How often the pane reads the world, in milliseconds.
const TICK_MS: i64 = 1_000;

/// How long one read of the server's cards may take, in seconds.
const CARDS_LIMIT_SECS: u64 = 5;

/// What the pane needs of the process around it.
pub struct Io<'a> {
    pub mux: &'a dyn Mux,
    /// The command that runs `overbridge`, for the commands the keys start.
    pub self_command: &'a [String],
    pub version: &'a str,
    /// The server's socket, for its change stream; none redraws on the state file and the timer only.
    pub events: Option<PathBuf>,
    /// Tells the server a sidebar is open, waiting at most the given time for it; the server is started when none answers.
    pub ping: Arc<Ping>,
    /// Goes to the next tab that needs the user, through the server's `next` action; it may block, so the pane runs it on a thread.
    pub next: Arc<dyn Fn() + Send + Sync>,
    /// Kills a workspace, unsaved work and all; the words it was refused with.
    pub remove: &'a dyn Fn(&str) -> Option<String>,
    pub err: &'a mut dyn Write,
}

impl std::fmt::Debug for Io<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Io").finish_non_exhaustive()
    }
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64() * 1000.0)
}

fn whole_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok())
        .unwrap_or(0)
}

/// The local zone's offset from UTC in minutes, from `date +%z`.
fn zone_offset_min() -> f64 {
    let text = Command::new("timeout")
        .args(["2", "date", "+%z"])
        .output()
        .ok()
        .and_then(|done| String::from_utf8(done.stdout).ok())
        .unwrap_or_default();
    let text = text.trim();
    let sign = if text.starts_with('-') { -1.0 } else { 1.0 };
    let digits = text.trim_start_matches(['+', '-']);
    let part = |range: std::ops::Range<usize>| {
        digits
            .get(range)
            .and_then(|each| each.parse::<f64>().ok())
            .unwrap_or(0.0)
    };

    sign * part(0..2).mul_add(60.0, part(2..4))
}

fn orchestration_tabs() -> Vec<OrchestrationTab> {
    let tab = |tab: &str, label: &str, pane: bool| OrchestrationTab {
        tab: tab.to_owned(),
        label: label.to_owned(),
        pane,
    };

    vec![
        tab("@root", "Orchestrator", false),
        tab("@work", "Tickets", true),
        tab("@prs", "Pull Requests", true),
        tab("@requests", "Requests", true),
        tab("@local-review", "Local review", true),
        tab("@perf", "Stats", true),
        tab("@explore", "Explore", true),
    ]
}

fn read_state_file(file: &Path) -> Value {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null)
}

/// The repos a workspace holds, each with its worktree folder.
fn repo_trees(state: &Value, root: &Path, ws: &str) -> Vec<(String, PathBuf)> {
    state
        .get("workspaces")
        .and_then(|all| all.get(ws))
        .and_then(|record| record.get("repos"))
        .and_then(Value::as_object)
        .map_or_default(|repos| {
            repos
                .keys()
                .map(|repo| (repo.clone(), root.join(ws).join(repo)))
                .collect()
        })
}

fn claims_of(state: &Value, ws: &str) -> Option<Vec<Claim>> {
    let repos = state
        .get("workspaces")?
        .get(ws)?
        .get("repos")?
        .as_object()?;

    Some(
        repos
            .iter()
            .map(|(repo, claim)| Claim {
                repo: repo.clone(),
                branch: claim
                    .get("branch")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            })
            .collect(),
    )
}

/// Run `overbridge sidebar [--ws name|@tab]`: the exit code, or none for another `sidebar` command.
pub fn run(env: &Env, args: &[String], io: &mut Io<'_>) -> Option<i32> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let own = match words.as_slice() {
        ["sidebar"] => env.name.clone(),
        ["sidebar", "--ws", name] => Some((*name).to_owned()),
        _ => return None,
    };
    let Some(own) = own else {
        writeln!(
            io.err,
            "overbridge: no workspace: run it from one, or pass --ws"
        )
        .unwrap_or_default();

        return Some(1);
    };

    if !std::io::stdin().is_terminal() {
        writeln!(io.err, "overbridge sidebar needs a terminal").unwrap_or_default();

        return Some(1);
    }

    register_pane(env, io.mux, &own);

    let code = pane(env, io, &own);

    Some(code)
}

fn register_pane(env: &Env, mux: &dyn Mux, own: &str) {
    let Some(id) = mux.own_pane_id() else {
        return;
    };
    let folder = env.meta().join("sidebars");

    if std::fs::create_dir_all(&folder).is_ok() {
        // a pane that cannot be recorded is only focused less precisely
        let _written = std::fs::write(folder.join(own), id);
    }
}

type Source<'a> = StateSource<'a, RootCards<'a>>;

/// How long the bare clone's HEAD may take to read.
const BASE_LIMIT: Duration = Duration::from_secs(5);

/// A repo's default branch: the registered one, else the bare clone's HEAD.
fn default_base(root: &Path, repo: &str) -> Option<String> {
    let text = std::fs::read_to_string(root.join("repos.toml")).unwrap_or_default();

    base_branch(registered_branch(&text, repo), || {
        let spec = RepoSpec {
            name: repo.to_owned(),
            url: String::new(),
            default_branch: None,
        };

        ob_git::default_branch(root, &spec, BASE_LIMIT).ok()
    })
}

/// The workspace listing over the files under `root`.
fn listing(root: &Path) -> Listing<'static> {
    let stacks = root.to_path_buf();

    Listing::new(
        root.to_path_buf(),
        ListingInputs {
            now_ms: Box::new(whole_ms),
            alive: Box::new(|pid| u32::try_from(pid).is_ok_and(pid_alive)),
            head_of: Box::new(head_sha),
            layers: Box::new(move |repo, branch| stack_layers(&stacks, repo, branch)),
        },
    )
}

/// The readers of one poll, wired to the files under `meta`.
fn polling<'a>(
    env: &Env,
    mux: &'a dyn Mux,
    program: &[String],
    meta: &Path,
) -> Polling<'a, Source<'a>, RootJudge<'a>, RootExtras<'a>> {
    let state_file = meta.join("state.json");
    let meta = meta.to_path_buf();
    let config = Rc::new(RefCell::new(RootConfig::new(
        env.root.join("config.yml"),
        Box::new(now_ms),
    )));
    let decorators = Rc::new(RefCell::new(Decorators::new(
        &meta,
        program,
        DecoratorWiring {
            specs: Box::new({
                let config = Rc::clone(&config);

                move || config.borrow_mut().decorators()
            }),
            alive: Box::new(pid_alive),
            token: Box::new(|| format!("{}-{}", std::process::id(), whole_ms())),
            now_ms: Box::new(now_ms),
        },
    )));
    let listing = Rc::new(listing(&env.root));
    let reach = reach(&meta, &listing);
    let agent = AgentCards::new(
        meta.clone(),
        Box::new(now_ms),
        Box::new(|pid| format!("{pid:.0}").parse::<u32>().is_ok_and(pid_alive)),
    );
    let card_facts = CardFactsReader::new(
        meta.clone(),
        env.root.clone(),
        CardFactsInputs {
            now_ms: Box::new(now_ms),
            head_time: Box::new(|tree| head_time(|wt| CliGit::default().head_time_ms(wt), tree)),
            idle_days: Box::new({
                let config = Rc::clone(&config);
                let (state_file, root) = (state_file.clone(), env.root.clone());

                move |ws| {
                    config
                        .borrow_mut()
                        .idle_days(ws, || repo_trees(&read_state_file(&state_file), &root, ws))
                }
            }),
        },
    );
    let badges = badges(&meta, Rc::clone(&listing));
    let cards = RootCards::new(
        agent,
        card_facts,
        Box::new(move |tab, queue: Option<&QueueView>| badges.read(tab, queue)),
    );
    let source = StateSource::new(state_file.clone(), mux, orchestration_tabs(), cards, reach);
    let feed = CardFeed::new(view_reader(program, CARDS_LIMIT_SECS));
    let git_facts = GitFacts::new(
        CliGit::default(),
        meta.clone(),
        env.root.clone(),
        Box::new(move |ws| claims_of(&read_state_file(&state_file), ws)),
        Box::new({
            let root = env.root.clone();

            move |repo| default_base(&root, repo)
        }),
    );
    let judge = RootJudge::new(JudgeReads {
        reaped: Box::new({
            let meta = meta.clone();

            move || read_reap_marks(&meta, now_ms())
        }),
        cards: Box::new(move || {
            feed.refresh(Box::new(|_change| {}));

            Ok(feed.current())
        }),
        facts: Box::new(move |ws| git_facts.facts(ws)),
        now_ms: Box::new(now_ms),
        noted: Box::new({
            let mut notes = StageNotes::new(meta.clone(), Box::new(whole_ms));

            move |tab, progress| notes.note(tab, progress)
        }),
        orchestrator: Box::new(|tab| tab == "@root"),
    });
    let hint = RefCell::new(ErrorHint::new(&meta, Box::new(now_ms)));
    let extras = RootExtras::new(
        meta.join("limits.json"),
        Around {
            decorators: Box::new({
                let decorators = Rc::clone(&decorators);

                move || decorators.borrow().ids()
            }),
            tick: Box::new({
                let decorators = Rc::clone(&decorators);

                move |ids, rows| decorators.borrow_mut().tick(ids, rows)
            }),
            working_hours: Box::new({
                let config = Rc::clone(&config);

                move || Ok(config.borrow_mut().working_hours())
            }),
            errors: Box::new(move || Ok(hint.borrow_mut().read())),
        },
    );
    let ids = Rc::clone(&decorators);
    Polling::new(source, judge, extras, Box::new(move || ids.borrow().ids()))
}

/// What the poll's source reads: the check queue and the listing of the state's workspaces.
fn reach<'a>(meta: &Path, listing: &Rc<Listing<'a>>) -> SourceReach<'a> {
    let queue = QueueRead::new(
        meta.join("check-queue"),
        Box::new(|pid| u32::try_from(pid).is_ok_and(pid_alive)),
    );

    SourceReach {
        queue: Box::new(move || Ok(Some(queue.read()))),
        records: Box::new({
            let listing = Rc::clone(listing);

            move |state| listing.records(state)
        }),
        watched: Box::new({
            let listing = Rc::clone(listing);

            move |state| listing.watched(state)
        }),
    }
}

/// The tab badges, read from the caches and records under `meta`.
fn badges<'a>(meta: &Path, listing: Rc<Listing<'a>>) -> TabBadges<'a> {
    let (cache, requests, state, meta) = (
        meta.to_path_buf(),
        meta.to_path_buf(),
        meta.join("state.json"),
        meta.to_path_buf(),
    );

    TabBadges::new(BadgeSources {
        read: Box::new(move |name| {
            let text = std::fs::read_to_string(cache.join(name)).ok()?;

            serde_json::from_str(&text).ok()
        }),
        silence: Box::new(move || {
            Silence::new(
                read_state_file(&meta.join("silenced.json")),
                read_state_file(&meta.join("mentions.json")),
            )
        }),
        requests: Box::new(move || {
            let now = whole_ms();
            let waiting: Vec<_> = ob_request::Store::new(&requests)
                .list()
                .into_iter()
                .filter(|record| {
                    matches!(
                        record.effective_status(now),
                        ob_request::Status::Pending | ob_request::Status::Manual
                    )
                })
                .collect();

            Some(Waiting {
                count: waiting.len(),
                tainted: waiting.iter().filter(|record| record.tainted).count(),
            })
        }),
        reviews: Box::new(move || Some(waiting_reviews(&read_state_file(&state), &listing))),
    })
}

/// How many local reviews the user has not approved: the listed marks and the iceboxes kept for one.
fn waiting_reviews(state: &Value, listing: &Listing<'_>) -> usize {
    let live = listing
        .records(state)
        .iter()
        .filter(|record| record.local_review && !record.hidden)
        .count();
    let iceboxed = state
        .get("workspaces")
        .and_then(Value::as_object)
        .map_or(0, |all| {
            all.iter()
                .filter(|(ws, record)| {
                    let since = record.pointer("/iceboxed/since").and_then(Value::as_str);

                    record.pointer("/iceboxed/reason").and_then(Value::as_str)
                        == Some("local review")
                        && !review_approved(state, ws, since)
                })
                .count()
        });

    live.saturating_add(iceboxed)
}

fn pane(env: &Env, io: &mut Io<'_>, own: &str) -> i32 {
    let meta = env.meta();
    let program = io.self_command.to_vec();
    let mux = io.mux;
    let polling = polling(env, mux, &program, &meta).with_presence(presence(env, &io.ping));
    let own_tab = own.to_owned();
    let next = {
        let next = Arc::clone(&io.next);

        move || {
            let next = Arc::clone(&next);

            // the switch outlives this key press; its failure shows in the tab that did not change
            let _started = std::thread::spawn(move || next());
        }
    };
    let cwd = env.root.join(own);
    let cwd_text = cwd.to_string_lossy().into_owned();
    let site = Site {
        mux,
        meta: &meta,
        own,
        cwd: &cwd_text,
        program: &program,
        remove: io.remove,
    };
    let source = binding_source(env.root.join("config.yml"));
    let mut facts = binding_facts(env, &meta, &program, Rc::clone(&source));

    facts.item = own_item(&meta, own);

    let bindings = MuxBindings::new(own, &meta, &program, facts);
    let layout_file: PathBuf = meta.join("layout-choice");
    let views = Views::new(
        sidebar_layout(&env.root),
        layout_file,
        ViewReach {
            listed: group_lister(&env.root),
            reload: Box::new({
                let source = Rc::clone(&source);

                move || {
                    source.borrow_mut().reload();
                }
            }),
        },
    );
    let offset = zone_offset_min();
    let history_dir = meta.join("history");
    let calls = RefCell::new(ToolCallCache::default());
    let (pace, setting_fault) = pace_of(
        std::fs::read_to_string(env.root.join("repos.toml"))
            .ok()
            .as_deref(),
    );
    let drawing = Drawing::new(
        own,
        None,
        io.version.to_owned(),
        DrawReads {
            now_ms: Box::new(now_ms),
            offset_min: Box::new(move || offset),
            tool_calls: Box::new(move |tab| {
                calls
                    .borrow_mut()
                    .recent(&ob_history::store::file_for(&history_dir, tab), 3)
            }),
            bound: Box::new(move || {
                let read = source.borrow();

                (bound_keys(read.bindings()), read.fault().map(str::to_owned))
            }),
        },
    )
    .with_pace(pace, setting_fault);
    let world = Sidebar::new(Parts {
        mux,
        own: own_tab,
        tabs: MuxTabs {
            mux,
            meta: &meta,
            own,
            next: &next,
        },
        actions: MuxActions::new(site),
        bindings,
        views,
        polling,
        throttle: throttle(env, mux, &meta, own),
        drawing,
        diff: DiffSeeder::new(mux, own, &program, &cwd_text),
        digits: Digits::new(&meta),
    });
    let mut app = App::new(world, own);

    let events = io.events.take();

    exit_code(io, run_pane(&mut app, &meta, events))
}

/// Run the pane on the timer and on a wake from the state file and the server's change stream; on the timer alone when the wake source cannot be made.
fn run_pane<P: ob_pane::Pane>(
    app: &mut P,
    meta: &Path,
    events: Option<PathBuf>,
) -> std::io::Result<()> {
    let Ok((poke, source)) = ob_pane::wakes() else {
        return ob_pane::run(app, TICK_MS);
    };

    wake::start(&poke, meta.join("state.json"), events);

    ob_pane::run_woken(app, TICK_MS, &source)
}

/// The pane's exit code: 0 after a clean loop, else 1 with the reason on stderr.
fn exit_code<E: std::fmt::Display>(io: &mut Io<'_>, ended: Result<(), E>) -> i32 {
    match ended {
        Ok(()) => 0,
        Err(why) => {
            writeln!(io.err, "overbridge sidebar: {why}").unwrap_or_default();

            1
        }
    }
}

/// The ping that tells the server this sidebar is open, paced by the root config's `sidebar-run.presence`.
fn presence(env: &Env, ping: &Arc<Ping>) -> Presence<'static> {
    let section = RootConfig::new(env.root.join("config.yml"), Box::new(now_ms))
        .section()
        .presence;

    Presence::new(
        u64::from(section.every.millis()),
        Box::new(whole_ms),
        Box::new(in_background(
            Arc::clone(ping),
            Duration::from_millis(u64::from(section.timeout.millis())),
        )),
    )
}

/// What a group view asks of the decorators: the group order of the one it names.
type Lister = dyn Fn(&str) -> Vec<String>;

/// The group order of the decorator a group view names, read from the root config.
fn group_lister(root: &Path) -> Box<Lister> {
    let config = RefCell::new(RootConfig::new(root.join("config.yml"), Box::new(now_ms)));

    Box::new(move |id| {
        config
            .borrow_mut()
            .decorators()
            .into_iter()
            .find(|spec| spec.id == id)
            .map_or_default(|spec| spec.groups)
    })
}

fn throttle<'a>(env: &Env, mux: &'a dyn Mux, meta: &Path, own: &str) -> Throttle<'a> {
    Throttle::new(
        mux,
        meta.to_path_buf(),
        own,
        hidden_poll_ms(&env.root),
        Box::new(|| i64::try_from(whole_ms()).unwrap_or(i64::MAX)),
    )
}

/// `mux.hidden-poll` of the root config, in milliseconds; the default when the config is missing or does not fit the section.
fn hidden_poll_ms(root: &Path) -> i64 {
    std::fs::read_to_string(root.join("config.yml"))
        .ok()
        .and_then(|text| ob_cli::parse_yaml(&text, "config.yml").ok())
        .and_then(|found| MuxSection::load(&found).ok())
        .unwrap_or_default()
        .hidden_poll_ms()
}

/// `[sidebar] layout` of `repos.toml`; `auto` when it is missing, unreadable or names no layout.
fn sidebar_layout(root: &Path) -> Layout {
    std::fs::read_to_string(root.join("repos.toml"))
        .ok()
        .and_then(|text| text.parse::<toml::Table>().ok())
        .and_then(|table| {
            table
                .get("sidebar")?
                .get("layout")?
                .as_str()
                .and_then(Layout::parse)
        })
        .unwrap_or(Layout::Auto)
}

/// The root config's bindings, read from `file` when it changed.
fn binding_source(file: PathBuf) -> Rc<RefCell<BindingSource<'static>>> {
    Rc::new(RefCell::new(BindingSource::new(
        file,
        BoundReads {
            load: Box::new(|path| {
                ob_config::load_root_layers(path)
                    .map(|layers| layers.to_json().get("bindings").cloned())
                    .map_err(|why| why.to_string())
            }),
            mtime: Box::new(|path| {
                let modified = std::fs::metadata(path)
                    .and_then(|meta| meta.modified())
                    .ok()?;

                Some(modified.duration_since(UNIX_EPOCH).ok()?.as_secs_f64())
            }),
            has_block: Box::new(|path| {
                std::fs::read_to_string(path).is_ok_and(|text| has_bindings_block(&text))
            }),
        },
    )))
}

fn binding_facts<'a>(
    env: &Env,
    meta: &Path,
    program: &[String],
    source: Rc<RefCell<BindingSource<'static>>>,
) -> Facts<'a> {
    let state = meta.join("state.json");
    let (known, inboxes) = (state.clone(), meta.to_path_buf());

    Facts {
        reload: Box::new(move || source.borrow_mut().sidebar_after_reload()),
        item: Box::new(|| None),
        iceboxed: Box::new(move |ws| {
            read_state_file(&state)
                .get("workspaces")
                .and_then(|all| all.get(ws))
                .and_then(|record| record.get("iceboxed"))
                .is_some_and(|mark| !mark.is_null())
        }),
        deliver: Box::new(move |ws, text| {
            if is_orchestration_tab(ws) && !runs_agent(ws) {
                return Err(format!("{ws} runs no agent"));
            }
            // an orchestration tab has no workspace record
            if !is_orchestration_tab(ws)
                && read_state_file(&known)
                    .get("workspaces")
                    .and_then(|all| all.get(ws))
                    .is_none()
            {
                return Err(format!("there is no workspace {ws}"));
            }

            if push(&inboxes, ws, Notice::Message, text, &SystemPace) {
                Ok(())
            } else {
                Err(format!("could not write {ws}'s inbox"))
            }
        }),
        env: vec![
            (
                "OVERBRIDGE_ROOT".to_owned(),
                env.root.to_string_lossy().into_owned(),
            ),
            ("OVERBRIDGE_SELF".to_owned(), program.join(" ")),
        ],
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{Listing, ListingInputs, hidden_poll_ms, waiting_reviews};

    #[test]
    fn an_approved_icebox_leaves_the_review_count() {
        let listing = Listing::new(
            "/ws".into(),
            ListingInputs {
                now_ms: Box::new(|| 0),
                alive: Box::new(|_| false),
                head_of: Box::new(|_| None),
                layers: Box::new(|_, _| Vec::new()),
            },
        );
        let held = serde_json::json!({ "iceboxed": { "since": "t1", "reason": "local review" } });
        let state = serde_json::json!({
            "reviewApproved": { "done": "t1" },
            "workspaces": { "done": held, "held": held },
        });

        assert_eq!(waiting_reviews(&state, &listing), 1);
    }

    fn read(config: Option<&str>) -> i64 {
        let dir = tempfile::tempdir().expect("tempdir");

        if let Some(text) = config {
            std::fs::write(dir.path().join("config.yml"), text).expect("write");
        }

        hidden_poll_ms(dir.path())
    }

    #[test]
    fn the_root_config_sets_the_hidden_interval_and_a_bad_one_keeps_the_default() {
        assert_eq!(
            [
                read(None),
                read(Some("mux:\n  hidden-poll: 2m\n")),
                read(Some("mux:\n  hidden-poll: 0s\n")),
                read(Some("mux:\n  hidden-poll: 5\n")),
            ],
            [30_000, 120_000, 0, 30_000]
        );
    }
}
