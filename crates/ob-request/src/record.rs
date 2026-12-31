pub(crate) use ob_fs::hex;
use serde_json::{Map, Value};
use sha2::{Digest as _, Sha256};

use crate::policy::argv_problem;

/// The words are the ones in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Pending,
    Running,
    Done,
    Failed,
    Denied,
    Expired,
    Refused,
    /// Sudo: shown, never run.
    Manual,
}

impl Status {
    const ALL: [Self; 8] = [
        Self::Pending,
        Self::Running,
        Self::Done,
        Self::Failed,
        Self::Denied,
        Self::Expired,
        Self::Refused,
        Self::Manual,
    ];

    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Denied => "denied",
            Self::Expired => "expired",
            Self::Refused => "refused",
            Self::Manual => "manual",
        }
    }

    #[must_use]
    pub const fn is_terminal(self) -> bool {
        !matches!(self, Self::Pending | Self::Running)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Approving allows the tool call once and runs nothing.
    Permission,
}

impl Kind {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Permission => "permission",
        }
    }
}

/// A request still running this long past its timeout reads as failed: its runner is gone.
const RUNNER_SLACK_MS: u64 = 60_000;

/// Fields only the runner sets (decision, result) are not read here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub id: String,
    pub argv: Vec<String>,
    pub argv_key: String,
    pub cwd: String,
    pub ws: String,
    pub session: Option<String>,
    pub turn: Option<String>,
    /// Agent-written: shown to the user as such, never trusted.
    pub why: String,
    pub reaches: Option<String>,
    pub undo: Option<String>,
    pub tainted: bool,
    pub taint: Vec<String>,
    pub created_at: u64,
    pub expires_at: u64,
    pub timeout_ms: u64,
    pub status: Status,
    pub digest: String,
    pub kind: Option<Kind>,
    /// `startedAt`, set once a runner has it.
    pub started_at: Option<u64>,
    /// `decidedAt`, set once the user has decided.
    pub decided_at: Option<u64>,
    pub note: Option<String>,
    /// `whyYou`, set on a command handed to the user.
    pub why_you: Option<String>,
    /// What a handed command has printed: live while it runs, then its result.
    pub output: Option<String>,
    /// The user asked a running command to stop.
    pub stop: bool,
    /// How long the finished run took.
    pub ran_ms: Option<u64>,
}

fn sha256_of(value: &Value) -> String {
    hex(&Sha256::digest(value.to_string().as_bytes()))
}

/// sha256 of the argv as JSON.
#[must_use]
pub fn argv_key(argv: &[String]) -> String {
    sha256_of(&Value::from(argv))
}

/// What an approval authorises.
#[derive(Debug, Clone, Copy)]
pub struct Identity<'req> {
    pub id: &'req str,
    pub argv: &'req [String],
    pub cwd: &'req str,
    pub ws: &'req str,
    pub timeout_ms: u64,
    pub kind: Option<Kind>,
}

#[must_use]
pub fn digest_of(identity: &Identity<'_>) -> String {
    let mut parts = vec![
        Value::from(identity.id),
        Value::from(identity.argv),
        Value::from(identity.cwd),
        Value::from(identity.ws),
        Value::from(identity.timeout_ms),
    ];

    parts.extend(identity.kind.map(|kind| Value::from(kind.word())));

    sha256_of(&Value::Array(parts))
}

fn text(raw: &Map<String, Value>, key: &str) -> Option<String> {
    raw.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn texts(raw: &Map<String, Value>, key: &str) -> Option<Vec<String>> {
    raw.get(key)?
        .as_array()?
        .iter()
        .map(|item| item.as_str().map(str::to_owned))
        .collect()
}

/// Absent is a command; an unknown value makes the file unreadable.
fn kind_of(raw: &Map<String, Value>) -> Result<Option<Kind>, ()> {
    raw.get("kind").map_or(Ok(None), |value| {
        if value.as_str() == Some(Kind::Permission.word()) {
            Ok(Some(Kind::Permission))
        } else {
            Err(())
        }
    })
}

fn number(raw: &Map<String, Value>, key: &str) -> Option<u64> {
    raw.get(key).and_then(Value::as_u64)
}

fn is_id(text: &str) -> bool {
    text.len() == 32
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

impl Record {
    /// The digest must still match what the file says it authorises.
    #[must_use]
    pub fn parse(raw: &Value) -> Option<Self> {
        let record = Self::fields(raw.as_object()?)?;
        let sound = record.argv_key == argv_key(&record.argv)
            && record.digest == digest_of(&record.identity());

        sound.then_some(record)
    }

    #[must_use]
    pub fn identity(&self) -> Identity<'_> {
        Identity {
            id: &self.id,
            argv: &self.argv,
            cwd: &self.cwd,
            ws: &self.ws,
            timeout_ms: self.timeout_ms,
            kind: self.kind,
        }
    }

    fn fields(raw: &Map<String, Value>) -> Option<Self> {
        let id = text(raw, "id").filter(|id| is_id(id))?;
        let argv = texts(raw, "argv").filter(|argv| argv_problem(argv).is_none())?;
        let status = text(raw, "status")
            .and_then(|word| Status::ALL.into_iter().find(|status| status.word() == word))?;

        (number(raw, "v")? == 1).then_some(())?;

        Some(Self {
            argv_key: text(raw, "argvKey")?,
            cwd: text(raw, "cwd")?,
            ws: text(raw, "ws")?,
            session: text(raw, "session"),
            turn: text(raw, "turn"),
            why: text(raw, "why")?,
            reaches: text(raw, "reaches"),
            undo: text(raw, "undo"),
            tainted: raw.get("tainted")?.as_bool()?,
            taint: texts(raw, "taint")?,
            created_at: number(raw, "createdAt")?,
            expires_at: number(raw, "expiresAt")?,
            timeout_ms: number(raw, "timeoutMs")?,
            digest: text(raw, "digest")?,
            started_at: number(raw, "startedAt"),
            decided_at: number(raw, "decidedAt"),
            note: text(raw, "note"),
            why_you: text(raw, "whyYou"),
            output: raw
                .get("result")
                .and_then(|result| result.get("output"))
                .or_else(|| raw.get("output"))
                .and_then(Value::as_str)
                .map(str::to_owned),
            stop: raw.get("stop").and_then(Value::as_bool) == Some(true),
            ran_ms: raw
                .get("result")
                .and_then(|result| result.get("ms"))
                .and_then(Value::as_u64),
            kind: kind_of(raw).ok()?,
            id,
            argv,
            status,
        })
    }

    /// Two-space JSON and a newline, keys in a fixed order.
    #[must_use]
    pub fn to_file(&self) -> String {
        let mut fields = Map::new();

        fields.insert("v".into(), 1.into());
        fields.insert("id".into(), self.id.as_str().into());
        fields.insert("argv".into(), Value::from(self.argv.as_slice()));
        fields.insert("argvKey".into(), self.argv_key.as_str().into());
        fields.insert("cwd".into(), self.cwd.as_str().into());
        fields.insert("ws".into(), self.ws.as_str().into());
        fields.insert("why".into(), self.why.as_str().into());
        fields.insert("tainted".into(), self.tainted.into());
        fields.insert("taint".into(), Value::from(self.taint.as_slice()));
        fields.insert("createdAt".into(), self.created_at.into());
        fields.insert("expiresAt".into(), self.expires_at.into());
        fields.insert("timeoutMs".into(), self.timeout_ms.into());
        fields.insert("status".into(), self.status.word().into());
        fields.insert("digest".into(), self.digest.as_str().into());

        if let Some(why_you) = &self.why_you {
            fields.insert("whyYou".into(), why_you.as_str().into());
        }

        if let Some(output) = &self.output {
            fields.insert("output".into(), output.as_str().into());
        }

        if self.stop {
            fields.insert("stop".into(), true.into());
        }

        if let Some(kind) = self.kind {
            fields.insert("kind".into(), kind.word().into());
        }

        if let Some(reaches) = &self.reaches {
            fields.insert("reaches".into(), reaches.as_str().into());
        }

        if let Some(undo) = &self.undo {
            fields.insert("undo".into(), undo.as_str().into());
        }

        if let Some(session) = &self.session {
            fields.insert("session".into(), session.as_str().into());
        }

        if let Some(turn) = &self.turn {
            fields.insert("turn".into(), turn.as_str().into());
        }

        let mut file = serde_json::to_string_pretty(&Value::Object(fields)).unwrap_or_default();

        file.push('\n');

        file
    }

    /// Whatever the file says, a pending request past expiry is expired and one running long past its timeout is failed.
    #[must_use]
    pub fn effective_status(&self, now: u64) -> Status {
        let runner_gone = now
            >= self
                .started_at
                .unwrap_or(self.created_at)
                .saturating_add(self.timeout_ms)
                .saturating_add(RUNNER_SLACK_MS);

        if self.status == Status::Pending && now >= self.expires_at {
            Status::Expired
        } else if self.status == Status::Running && runner_gone {
            Status::Failed
        } else {
            self.status
        }
    }
}
