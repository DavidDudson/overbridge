//! Joins the `ob_proto::history` records to the reader's [`Record`]: each is written as a struct
//! literal, so a renamed or retyped field fails here and not as data a view silently drops. A
//! raw JSON writer in `ob-hook`, `ob-turn` or `obd`'s usage samples has a `read_back` test beside it;
//! other raw writers are not covered.

#![expect(
    clippy::float_cmp,
    reason = "the reader holds the writer's small integers as exact floats"
)]
#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "test helpers fail the test by panicking"
)]

use std::collections::BTreeMap;

use ob_history::record::Record;
use ob_proto::Extra;
use ob_proto::gui::TaskCounts;
use ob_proto::history::{
    AuditAction, AuditRecord, CheckCounts, CheckRecord, CheckReuseRecord, CheckRunMode,
    ClaudeEvent, ClaudeRecord, CommandClass, CompactionNote, ContextCall, ContextLoad,
    ContextRecord, DenialRecord, DenialSource, EngineErrorOp, EngineErrorRecord, FailReason,
    FindingOutcome, FindingRecord, HistoryRecord, HookImpl, HookName, HookOutcome, HookRecord,
    JobOutcome, JobRecord, LimitPoint, LimitSampleRecord, LoadKind, MachineSampleRecord, NxStats,
    ReclaimRecord, RequestHistoryRecord, ReuseOutcome, ReviewOutcomeItem, ReviewOutcomeRecord,
    ReviewRecord, ReviewRunStatus, ReviewTrigger, ReviewerTally, ScriptProfile, SeverityCounts,
    SkippedWhy, StageRecord, SubagentRecord, TasksRecord, TokenTotals, TurnContext, TurnRecord,
    TurnUsage, UsageRecord, UsageSampleRecord,
};
use pretty_assertions::assert_eq;
use serde_json::Number;

/// The line a writer appends, read as the views read it.
fn read(record: &HistoryRecord) -> Record {
    let line = serde_json::to_string(record).expect("a record serializes");
    serde_json::from_str(&line).unwrap_or_else(|err| panic!("{err}: {line}"))
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "every caller fills an optional field"
)]
fn text(value: &str) -> Option<String> {
    Some(value.to_owned())
}

fn number(value: u32) -> Number {
    Number::from(value)
}

/// Reads the record back as `$variant`, binding it to `$row`.
macro_rules! read_as {
    ($record:expr, $kind:ident) => {{
        let Record::$kind(row) = read(&HistoryRecord::$kind(Box::new($record))) else {
            panic!("read as another kind");
        };
        row
    }};
}

#[test]
fn claude() {
    let row = read_as!(
        ClaudeRecord {
            at: 1,
            event: ClaudeEvent::PreToolUse,
            tool: text("Bash"),
            id: text("call-1"),
            cls: Some(CommandClass::Test),
            label: text("cargo test"),
            pattern: text("cargo test -p X"),
            segs: Some(2),
            pipes: Some(3),
            script: Some(ScriptProfile {
                interp: "python".to_owned(),
                bytes: 4,
                imports: vec!["json".to_owned()],
                reads: 5,
                writes: 6,
                json: Some(true),
                extra: Extra::new(),
            }),
            out: Some(7),
            err: Some(8),
            lines: Some(9),
            fail: text("timeout"),
            session: text("session-1"),
            ntype: text("idle"),
            source: text("startup"),
            trigger: text("auto"),
            chars: Some(10),
            auto: Some(true),
            agent: text("agent-1"),
            atype: text("Explore"),
            extra: Extra::new(),
        },
        Claude
    );

    assert_eq!(row.at, 1.0);
    assert_eq!(
        [
            Some(row.event.as_str()),
            row.tool.as_deref(),
            row.id.as_deref(),
            row.cls.as_deref(),
            row.label.as_deref(),
            row.pattern.as_deref(),
            row.fail.as_deref(),
            row.session.as_deref(),
            row.ntype.as_deref(),
            row.source.as_deref(),
            row.trigger.as_deref(),
            row.agent.as_deref(),
            row.atype.as_deref(),
        ],
        [
            "PreToolUse",
            "Bash",
            "call-1",
            "test",
            "cargo test",
            "cargo test -p X",
            "timeout",
            "session-1",
            "idle",
            "startup",
            "auto",
            "agent-1",
            "Explore",
        ]
        .map(Some)
    );
    assert_eq!(
        [row.segs, row.pipes, row.out, row.err, row.lines, row.chars],
        [2.0, 3.0, 7.0, 8.0, 9.0, 10.0].map(Some)
    );
    assert_eq!(row.auto, Some(true));
    let script = row.script.as_deref().expect("a script");
    assert_eq!(script.interp, "python");
    assert_eq!(script.imports, ["json"]);
    assert_eq!([script.bytes, script.reads, script.writes], [4.0, 5.0, 6.0]);
    assert_eq!(script.json, Some(true));
}

#[test]
fn check() {
    let millis = |key: &str, ms| Some(BTreeMap::from([(key.to_owned(), number(ms))]));
    let row = read_as!(
        CheckRecord {
            at: 1,
            repo: "repo".to_owned(),
            command: "test".to_owned(),
            full: text("cargo test"),
            group: text("group"),
            cls: CommandClass::Test,
            classifier: Some(1),
            queued_ms: number(2),
            waits_ms: millis("cpu", 3),
            head_ms: millis("load", 4),
            heavy: Some(true),
            run_ms: number(5),
            exit: 6,
            killed: Some(true),
            limit_s: Some(number(7)),
            nx: Some(NxStats {
                hit: 8,
                miss: 9,
                replay: 10,
                startup_ms: Some(number(11)),
                daemon: Some(true),
                extra: Extra::new(),
            }),
            peak_bytes: None,
            cpu_ms: None,
            gpu_ms: None,
            reason: Some(FailReason::Compile),
            failed_tests: Some(number(12)),
            tree: text("tree"),
            dir: text("dir"),
            tool: None,
            targets: None,
            counts: Some(CheckCounts {
                passed: Some(1),
                failed: None,
                skipped: None,
                errors: None,
                warnings: None,
                tool_ms: None,
                extra: Extra::new(),
            }),
            mode: Some(CheckRunMode::Changed),
            detached: Some(true),
            load_percent: Some(number(13)),
            extra: Extra::new(),
        },
        Check
    );

    assert_eq!(
        [row.at, row.queued_ms, row.run_ms, row.exit],
        [1.0, 2.0, 5.0, 6.0]
    );
    assert_eq!(
        [&row.repo, &row.command, &row.cls],
        ["repo", "test", "test"]
    );
    assert_eq!(
        [&row.full, &row.group, &row.tree, &row.dir, &row.mode],
        [
            &text("cargo test"),
            &text("group"),
            &text("tree"),
            &text("dir"),
            &text("changed"),
        ]
    );
    let waits = row.waits_ms.as_ref().and_then(|map| map.get("cpu"));
    let head = row.head_ms.as_ref().and_then(|map| map.get("load"));
    assert_eq!([waits, head], [Some(&3.0), Some(&4.0)]);
    assert_eq!([row.heavy, row.killed, row.detached], [Some(true); 3]);
    assert_eq!(row.limit_s, Some(7.0));
    assert_eq!(row.classifier, Some(1));
    assert_eq!(row.reason.as_deref(), Some("compile"));
    assert_eq!(row.failed_tests, Some(12));
    assert_nx(row.nx.expect("nx stats"));
}

fn assert_nx(nx: ob_history::record::Nx) {
    assert_eq!([nx.hit, nx.miss, nx.replay], [8.0, 9.0, 10.0]);
    assert_eq!(nx.startup_ms, Some(11.0));
    assert_eq!(nx.daemon, Some(true));
}

#[test]
fn check_reuse() {
    let row = read_as!(
        CheckReuseRecord {
            at: 1,
            repo: "repo".to_owned(),
            command: "test".to_owned(),
            full: text("cargo test"),
            group: text("group"),
            cls: CommandClass::Test,
            classifier: Some(1),
            outcome: ReuseOutcome::Replayed,
            extra: Extra::new(),
        },
        CheckReuse
    );

    assert_eq!(row.at, 1.0);
    assert_eq!(
        [&row.repo, &row.command, &row.cls, &row.outcome],
        ["repo", "test", "test", "replayed"]
    );
    assert_eq!([row.full, row.group], [text("cargo test"), text("group")]);
}

/// Distinct in every field, so a swapped pair shows.
fn turn_usage() -> TurnUsage {
    TurnUsage {
        input: 1,
        output: 2,
        cache_create: 3,
        cache_create1h: 4,
        cache_read: 5,
        thinking: 6,
        calls: 7,
        web_search: 8,
        web_fetch: 9,
        models: BTreeMap::from([("opus".to_owned(), 10)]),
        last_context: 11,
        peak_context: 12,
        sidechain_calls: 13,
        by_model: Some(BTreeMap::from([(
            "opus".to_owned(),
            TokenTotals {
                input: 14,
                output: 17,
                cache_create: 18,
                cache_create1h: 19,
                cache_read: 20,
                thinking: 21,
                calls: 22,
                web_search: 23,
                web_fetch: 24,
                extra: Extra::new(),
            },
        )])),
        compactions: Some(vec![CompactionNote {
            trigger: text("auto"),
            before: Some(15),
            after: Some(16),
            extra: Extra::new(),
        }]),
        session: text("session-1"),
        extra: Extra::new(),
    }
}

fn assert_usage(usage: &ob_history::record::Usage) {
    let tokens = usage.tokens;
    assert_eq!(
        [
            tokens.input,
            tokens.output,
            tokens.cache_create,
            tokens.cache_create_1h,
            tokens.cache_read,
            tokens.thinking,
            tokens.calls,
            tokens.web_search,
            tokens.web_fetch,
        ],
        [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0]
    );
    assert_eq!(usage.models.get("opus"), Some(&10.0));
    assert_eq!(
        [
            usage.last_context,
            usage.peak_context,
            usage.sidechain_calls
        ],
        [11.0, 12.0, 13.0]
    );
    let by_model = usage.by_model.as_ref().and_then(|map| map.get("opus"));
    let by_model = by_model.map(|model| {
        [
            model.input,
            model.output,
            model.cache_create,
            model.cache_create_1h,
            model.cache_read,
            model.thinking,
            model.calls,
            model.web_search,
            model.web_fetch,
        ]
    });
    assert_eq!(
        by_model,
        Some([14.0, 17.0, 18.0, 19.0, 20.0, 21.0, 22.0, 23.0, 24.0])
    );
    let note = usage
        .compactions
        .iter()
        .flatten()
        .next()
        .expect("a compaction");
    assert_eq!(note.trigger.as_deref(), Some("auto"));
    assert_eq!([note.before, note.after], [Some(15.0), Some(16.0)]);
    assert_eq!(usage.session.as_deref(), Some("session-1"));
}

#[test]
fn usage() {
    let row = read_as!(
        UsageRecord {
            at: 1,
            usage: turn_usage(),
        },
        Usage
    );

    assert_eq!(row.at, 1.0);
    assert_usage(&row.usage);
}

#[test]
fn subagent() {
    let row = read_as!(
        SubagentRecord {
            at: 1,
            agent: "agent-1".to_owned(),
            atype: text("Explore"),
            usage: turn_usage(),
            extra: Extra::new(),
        },
        Subagent
    );

    assert_eq!(row.at, 1.0);
    assert_eq!(row.agent, "agent-1");
    assert_eq!(row.atype.as_deref(), Some("Explore"));
    assert_usage(&row.usage);
}

#[test]
fn context() {
    let record = ContextRecord {
        at: 1,
        context: TurnContext {
            start: Some(2),
            end: 3,
            added: Some(4),
            calls: vec![ContextCall {
                id: "call-1".to_owned(),
                tool: text("Read"),
                before: 5,
                after: Some(6),
                added: Some(7),
                extra: Extra::new(),
            }],
            loads: vec![ContextLoad {
                kind: LoadKind::Memory,
                src: "CLAUDE.md".to_owned(),
                tokens: 8,
                call: text("call-1"),
                extra: Extra::new(),
            }],
            extra: Extra::new(),
        },
    };
    let Record::Context(row) = read(&HistoryRecord::Context(Box::new(record))) else {
        panic!("not a context record");
    };

    assert_eq!(row.at, 1.0);
    assert_eq!([row.start, row.end, row.added], [2.0, 3.0, 4.0].map(Some));
    let call = row.calls.first().expect("a call");
    assert_eq!(call.id, "call-1");
    assert_eq!(call.tool.as_deref(), Some("Read"));
    assert_eq!(
        [call.before, call.after, call.added],
        [5.0, 6.0, 7.0].map(Some)
    );
    let load = row.loads.first().expect("a load");
    assert_eq!([&load.kind, &load.src], ["memory", "CLAUDE.md"]);
    assert_eq!(load.tokens, 8.0);
    assert_eq!(load.call.as_deref(), Some("call-1"));
}

fn severity([change_requested, nit, future]: [u64; 3]) -> SeverityCounts {
    SeverityCounts {
        change_requested,
        nit,
        future,
        extra: Extra::new(),
    }
}

fn reviewer_tally() -> ReviewerTally {
    ReviewerTally {
        name: "bugs".to_owned(),
        in_scope: true,
        found: severity([1, 2, 3]),
        kept: severity([4, 5, 6]),
        status: Some(ReviewRunStatus::TimedOut),
        reason: text("slow"),
        started_at: Some(7),
        ended_at: Some(8),
        ms: Some(number(9)),
        queue_ms: Some(number(10)),
        effort: text("high"),
        model: text("opus"),
        tokens: Some(11),
        cost_usd: Some(number(12)),
        findings: Some(vec![FindingRecord {
            id: "f1".to_owned(),
            severity: "nit".to_owned(),
            category: "tests".to_owned(),
            file: "a.rs".to_owned(),
            line: 13,
            summary: "weak".to_owned(),
            outcome: FindingOutcome::Fixed,
            extra: Extra::new(),
        }]),
        extra: Extra::new(),
    }
}

#[test]
fn review() {
    let row = read_as!(
        ReviewRecord {
            at: 1,
            repo: text("repo"),
            branch: text("branch"),
            head: text("head"),
            tree: text("tree"),
            pr: Some(2),
            lines: Some(3),
            own: true,
            reviewers: vec![reviewer_tally()],
            skipped: vec!["docs".to_owned()],
            run: text("run-1"),
            base: text("main"),
            trigger: Some(ReviewTrigger::ShipPr),
            started_at: Some(4),
            wall_ms: Some(number(5)),
            status: Some(ReviewRunStatus::Ok),
            skipped_why: Some(vec![SkippedWhy {
                name: "docs".to_owned(),
                reason: "no docs".to_owned(),
                extra: Extra::new(),
            }]),
            code_review: Some(true),
            panel: text("full"),
            cost_usd: Some(number(6)),
            derived: Some(true),
            extra: Extra::new(),
        },
        Review
    );

    assert_eq!(row.at, 1.0);
    assert_eq!(
        [
            &row.repo,
            &row.branch,
            &row.head,
            &row.tree,
            &row.run,
            &row.base,
            &row.trigger,
            &row.status,
            &row.panel,
        ]
        .map(Option::as_deref),
        [
            "repo", "branch", "head", "tree", "run-1", "main", "ship-pr", "ok", "full",
        ]
        .map(Some)
    );
    assert_eq!(
        [row.pr, row.lines, row.started_at, row.wall_ms, row.cost_usd],
        [2.0, 3.0, 4.0, 5.0, 6.0].map(Some)
    );
    assert!(row.own, "own");
    assert_eq!([row.code_review, row.derived], [Some(true); 2]);
    assert_eq!(row.skipped, ["docs"]);
    let why = row.skipped_why.iter().flatten().next().expect("a reason");
    assert_eq!([&why.name, &why.reason], ["docs", "no docs"]);
    assert_reviewer(row.reviewers.first().expect("a reviewer"));
}

fn assert_reviewer(tally: &ob_history::record::Reviewer) {
    assert_eq!(tally.name, "bugs");
    assert!(tally.in_scope, "inScope");
    let counts =
        [tally.found, tally.kept].map(|count| [count.change_requested, count.nit, count.future]);
    assert_eq!(counts, [[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]);
    assert_eq!(
        [&tally.status, &tally.reason, &tally.effort, &tally.model].map(Option::as_deref),
        ["timed-out", "slow", "high", "opus"].map(Some)
    );
    assert_eq!(
        [
            tally.started_at,
            tally.ended_at,
            tally.ms,
            tally.queue_ms,
            tally.tokens,
            tally.cost_usd,
        ],
        [7.0, 8.0, 9.0, 10.0, 11.0, 12.0].map(Some)
    );
    let finding = tally.findings.iter().flatten().next().expect("a finding");
    assert_eq!(
        [
            &finding.id,
            &finding.severity,
            &finding.category,
            &finding.file,
            &finding.summary,
            &finding.outcome,
        ],
        ["f1", "nit", "tests", "a.rs", "weak", "fixed"]
    );
    assert_eq!(finding.line, 13.0);
}

#[test]
fn review_outcome() {
    let record = ReviewOutcomeRecord {
        at: 1,
        run: "run-1".to_owned(),
        outcomes: vec![ReviewOutcomeItem {
            id: "f1".to_owned(),
            outcome: FindingOutcome::Skipped,
            extra: Extra::new(),
        }],
        inferred: Some(true),
        extra: Extra::new(),
    };
    let Record::ReviewOutcome(row) = read(&HistoryRecord::ReviewOutcome(Box::new(record))) else {
        panic!("not a review outcome");
    };

    assert_eq!(row.at, 1.0);
    assert_eq!(row.run, "run-1");
    let item = row.outcomes.first().expect("an outcome");
    assert_eq!([&item.id, &item.outcome], ["f1", "skipped"]);
    assert_eq!(row.inferred, Some(true));
}

#[test]
fn stage() {
    let record = StageRecord {
        at: 1,
        stage: "review".to_owned(),
        cell: text("cell"),
        from: text("plan"),
        extra: Extra::new(),
    };
    let Record::Stage(row) = read(&HistoryRecord::Stage(Box::new(record))) else {
        panic!("not a stage");
    };

    assert_eq!(row.at, 1.0);
    assert_eq!(row.stage, "review");
    assert_eq!([row.cell, row.from], [text("cell"), text("plan")]);
}

#[test]
fn tasks() {
    let record = TasksRecord {
        at: 1,
        counts: TaskCounts {
            left: 2,
            blocked: 3,
            acs_met: 4,
            acs_skipped: 5,
            acs_open: 6,
        },
        extra: Extra::new(),
    };
    let Record::Tasks(row) = read(&HistoryRecord::Tasks(Box::new(record))) else {
        panic!("not a tasks record");
    };

    assert_eq!(row.at, 1.0);
}

#[test]
fn turn() {
    let record = TurnRecord {
        at: 1,
        started_at: 2,
        category: "feature".to_owned(),
        extra: Extra::new(),
    };
    let Record::Turn(row) = read(&HistoryRecord::Turn(Box::new(record))) else {
        panic!("not a turn");
    };

    assert_eq!([row.at, row.started_at], [1.0, 2.0]);
    assert_eq!(row.category, "feature");
}

#[test]
fn reclaim() {
    let row = read_as!(
        ReclaimRecord {
            at: 1,
            reason: "memory".to_owned(),
            cpu_percent: number(2),
            mem_percent: number(3),
            procs: 4,
            killed: vec!["node".to_owned()],
            told: true,
            action: text("kill"),
            command: text("test"),
            slept_ms: Some(number(5)),
            extra: Extra::new(),
        },
        Reclaim
    );

    assert_eq!(
        [row.at, row.cpu_percent, row.mem_percent, row.procs],
        [1.0, 2.0, 3.0, 4.0]
    );
    assert_eq!(row.reason, "memory");
    assert_eq!(row.killed, ["node"]);
    assert!(row.told, "told");
    assert_eq!([row.action, row.command], [text("kill"), text("test")]);
    assert_eq!(row.slept_ms, Some(5.0));
}

#[test]
fn denial() {
    let record = DenialRecord {
        at: 1,
        source: DenialSource::Guard,
        tool: "Bash".to_owned(),
        rule: "rule".to_owned(),
        reason: "why".to_owned(),
        cls: Some(CommandClass::Git),
        extra: Extra::new(),
    };
    let Record::Denial(row) = read(&HistoryRecord::Denial(Box::new(record))) else {
        panic!("not a denial");
    };

    assert_eq!(row.at, 1.0);
    assert_eq!(
        [&row.source, &row.tool, &row.rule, &row.reason],
        ["guard", "Bash", "rule", "why"]
    );
    assert_eq!(row.cls.as_deref(), Some("git"));
}

#[test]
fn audit() {
    let record = AuditRecord {
        at: 1,
        action: AuditAction::RepoUnlock,
        target: "repo".to_owned(),
        ok: true,
        detail: None,
        extra: Extra::new(),
    };
    let Record::Audit(row) = read(&HistoryRecord::Audit(Box::new(record))) else {
        panic!("not an audit record");
    };

    assert_eq!(row.at, 1.0);
}

#[test]
fn request() {
    let record = RequestHistoryRecord {
        at: 1,
        event: "asked".to_owned(),
        program: "git".to_owned(),
        decision: None,
        tainted: false,
        exit: None,
        ms: None,
        extra: Extra::new(),
    };
    let Record::Request(row) = read(&HistoryRecord::Request(Box::new(record))) else {
        panic!("not a request");
    };

    assert_eq!(row.at, 1.0);
}

#[test]
fn hook() {
    let record = HookRecord {
        at: 1,
        hook: HookName::Guard,
        event: "PreToolUse".to_owned(),
        tool: None,
        ms: number(2),
        boot: number(3),
        stages: BTreeMap::new(),
        outcome: HookOutcome::Ok,
        impl_: None,
        extra: Extra::new(),
    };
    let Record::Hook(row) = read(&HistoryRecord::Hook(Box::new(record))) else {
        panic!("not a hook record");
    };

    assert_eq!(row.at, 1.0);
}

#[test]
fn job() {
    let row = read_as!(
        JobRecord {
            at: 1,
            job: "sweep".to_owned(),
            ms: number(2),
            outcome: JobOutcome::Skipped,
            exit: None,
            cpu_ms: Some(number(3)),
            children: Some(4),
            gh: Some(5),
            impl_: Some(HookImpl::Rust),
            extra: Extra::new(),
        },
        Job
    );

    assert_eq!([row.at, row.ms], [1.0, 2.0]);
    assert_eq!([&row.job, &row.outcome], ["sweep", "skipped"]);
    assert_eq!(
        [row.cpu_ms, row.children, row.gh],
        [3.0, 4.0, 5.0].map(Some)
    );
    assert_eq!(row.imp.as_deref(), Some("rust"));
}

#[test]
fn engine_error() {
    let row = read_as!(
        EngineErrorRecord {
            at: 1,
            fp: "fp".to_owned(),
            component: "obd".to_owned(),
            message: "boom".to_owned(),
            frame: text("frame"),
            stack: text("stack"),
            count: 2,
            ws: text("ws"),
            op: Some(EngineErrorOp {
                cmd: text("git"),
                argv: None,
                exit: None,
                ms: None,
                timeout: None,
                extra: Extra::new(),
            }),
            build: text("build"),
            fatal: Some(true),
            extra: Extra::new(),
        },
        EngineError
    );

    assert_eq!([row.at, row.count], [1.0, 2.0]);
    assert_eq!(
        [&row.fp, &row.component, &row.message],
        ["fp", "obd", "boom"]
    );
    assert_eq!(
        [&row.frame, &row.stack, &row.ws, &row.build].map(Option::as_deref),
        ["frame", "stack", "ws", "build"].map(Some)
    );
    assert_eq!(row.fatal, Some(true));
    let op = row.op.as_ref().expect("an op");
    assert_eq!(op["cmd"], "git");
}

#[test]
fn usage_sample() {
    let record = UsageSampleRecord {
        at: 1,
        rss_kb: 2,
        cpu: number(3),
        procs: 4,
        gpu: Some(number(5)),
        extra: Extra::new(),
    };
    let Record::UsageSample(row) = read(&HistoryRecord::UsageSample(Box::new(record))) else {
        panic!("not a usage sample");
    };

    assert_eq!(
        [row.at, row.rss_kb, row.cpu, row.procs],
        [1.0, 2.0, 3.0, 4.0]
    );
    assert_eq!(row.gpu, Some(5.0));
}

#[test]
fn machine_sample() {
    let record = MachineSampleRecord {
        at: 1,
        cpu: Some(number(2)),
        load1: Some(number(3)),
        mem_used_percent: number(4),
        mem_avail_kb: 5,
        mem_total_kb: 6,
        swap_used_percent: number(7),
        psi_memory: Some(number(8)),
        psi_cpu: Some(number(9)),
        psi_io: Some(number(10)),
        gpu: Some(number(11)),
        extra: Extra::new(),
    };
    let Record::MachineSample(row) = read(&HistoryRecord::MachineSample(Box::new(record))) else {
        panic!("not a machine sample");
    };

    assert_eq!(
        [
            row.at,
            row.mem_used_percent,
            row.mem_avail_kb,
            row.mem_total_kb,
            row.swap_used_percent,
        ],
        [1.0, 4.0, 5.0, 6.0, 7.0]
    );
    assert_eq!(
        [
            row.cpu,
            row.load1,
            row.psi_memory,
            row.psi_cpu,
            row.psi_io,
            row.gpu
        ],
        [2.0, 3.0, 8.0, 9.0, 10.0, 11.0].map(Some)
    );
}

#[test]
fn limit_sample() {
    let point = |pct, resets_at| {
        Some(LimitPoint {
            pct: number(pct),
            resets_at: number(resets_at),
            extra: Extra::new(),
        })
    };
    let record = LimitSampleRecord {
        at: 1,
        five_hour: point(2, 3),
        weekly: point(4, 5),
        extra: Extra::new(),
    };
    let Record::LimitSample(row) = read(&HistoryRecord::LimitSample(Box::new(record))) else {
        panic!("not a limit sample");
    };

    assert_eq!(row.at, 1.0);
    let points =
        [row.five_hour, row.weekly].map(|slot| slot.map(|point| [point.pct, point.resets_at]));
    assert_eq!(points, [Some([2.0, 3.0]), Some([4.0, 5.0])]);
}
