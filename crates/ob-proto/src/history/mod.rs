//! History records: one JSON object per line of `<meta>/history/<ws>.jsonl` and the other stores beside it
//! (`hook-timing`, `job-history`, `engine-errors`).
//!
//! A record is a struct per `kind` without its `kind` field; `HistoryRecord` adds it back when it writes, and
//! keeps a line whose kind this build does not know as `Unknown`, byte for byte.

mod claude;
mod ops;
mod review;
mod usage;

#[cfg(feature = "schema")]
use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer, ser::Error as _};
use serde_json::Value;

pub use claude::{ClaudeEvent, ClaudeRecord, CommandClass, ScriptProfile};
pub use ops::CLASSIFIER;
pub use ops::{
    AuditAction, AuditRecord, CallCaller, CallOutcome, CallRecord, CallRoute, CallSurface,
    CheckCounts, CheckRecord, CheckReuseRecord, CheckRunMode, DenialRecord, DenialSource,
    EngineErrorOp, EngineErrorRecord, FailReason, HookImpl, HookName, HookOutcome, HookRecord,
    JobOutcome, JobRecord, NxStats, ReclaimRecord, RequestHistoryRecord, ReuseOutcome, StageRecord,
    TasksRecord, TurnRecord,
};
pub use review::{
    FindingOutcome, FindingRecord, ReviewOutcomeItem, ReviewOutcomeRecord, ReviewRecord,
    ReviewRunStatus, ReviewTrigger, ReviewerTally, SeverityCounts, SkippedWhy,
};
pub use usage::{
    CompactionNote, ContextCall, ContextLoad, ContextRecord, LimitPoint, LimitSampleRecord,
    LoadKind, MachineSampleRecord, SpawnCount, SpawnsRecord, SubagentRecord, TokenTotals,
    TurnContext, TurnUsage, UsageRecord, UsageSampleRecord,
};

use crate::extra::Extra;

macro_rules! records {
    ($($variant:ident($ty:ty) => $kind:literal),+ $(,)?) => {
        /// One line of a history store.
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub enum HistoryRecord {
            $(#[doc = concat!("A `", $kind, "` record.")] $variant(Box<$ty>),)+
            /// A line whose `kind` this build does not know, as read (with its `kind`).
            Unknown(Extra),
        }

        impl HistoryRecord {
            /// The `kind` it is written with.
            #[must_use]
            pub fn kind(&self) -> &str {
                match self {
                    $(Self::$variant(_) => $kind,)+
                    Self::Unknown(map) => map.get("kind").and_then(Value::as_str).unwrap_or(""),
                }
            }
        }

        impl<'de> Deserialize<'de> for HistoryRecord {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let map = Extra::deserialize(deserializer)?;
                let kind = map.get("kind").and_then(Value::as_str).map(str::to_owned);
                match kind.as_deref() {
                    $(Some($kind) => {
                        let mut body = map.clone();
                        body.shift_remove("kind");
                        // a known kind with a shape this build cannot type is kept whole, as the stores keep
                        // it, rather than failing its file
                        Ok(serde_json::from_value(Value::Object(body))
                            .map_or(Self::Unknown(map), |record| Self::$variant(Box::new(record))))
                    })+
                    _ => Ok(Self::Unknown(map)),
                }
            }
        }

        impl Serialize for HistoryRecord {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let (kind, body) = match self {
                    $(Self::$variant(record) => ($kind, serde_json::to_value(record).map_err(S::Error::custom)?),)+
                    Self::Unknown(map) => return map.serialize(serializer),
                };
                let mut line = Extra::new();
                line.insert("kind".to_owned(), Value::String(kind.to_owned()));
                if let Value::Object(fields) = body {
                    line.extend(fields);
                }
                line.serialize(serializer)
            }
        }

        #[cfg(feature = "schema")]
        impl JsonSchema for HistoryRecord {
            fn schema_name() -> std::borrow::Cow<'static, str> {
                "HistoryRecord".into()
            }

            fn json_schema(generator: &mut SchemaGenerator) -> Schema {
                let kinds = vec![$(
                    schemars::json_schema!({
                        "allOf": [
                            generator.subschema_for::<$ty>(),
                            { "properties": { "kind": { "const": $kind } }, "required": ["kind"] },
                        ],
                    }),
                )+];
                let mut any = kinds;
                any.push(schemars::json_schema!({
                    "description": "A kind this build does not know, or a known kind with a shape it cannot type: kept as read.",
                    "type": "object",
                    "required": ["kind"],
                    "properties": { "kind": { "type": "string" } },
                }));
                schemars::json_schema!({
                    "description": "One history line: a known kind, or any other object with a kind, kept as read.",
                    "anyOf": any,
                })
            }
        }
    };
}

records! {
    Claude(ClaudeRecord) => "claude",
    Check(CheckRecord) => "check",
    CheckReuse(CheckReuseRecord) => "check-reuse",
    Usage(UsageRecord) => "usage",
    Context(ContextRecord) => "context",
    Subagent(SubagentRecord) => "subagent",
    Review(ReviewRecord) => "review",
    ReviewOutcome(ReviewOutcomeRecord) => "review-outcome",
    Stage(StageRecord) => "stage",
    Tasks(TasksRecord) => "tasks",
    Turn(TurnRecord) => "turn",
    Reclaim(ReclaimRecord) => "reclaim",
    Denial(DenialRecord) => "denial",
    Audit(AuditRecord) => "audit",
    Request(RequestHistoryRecord) => "request",
    Hook(HookRecord) => "hook",
    Job(JobRecord) => "job",
    Call(CallRecord) => "call",
    EngineError(EngineErrorRecord) => "engine-error",
    UsageSample(UsageSampleRecord) => "usage-sample",
    MachineSample(MachineSampleRecord) => "machine-sample",
    LimitSample(LimitSampleRecord) => "limit-sample",
    Spawns(SpawnsRecord) => "spawns",
}
