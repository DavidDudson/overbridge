//! JSON that keeps key order and prints as `JSON.stringify(v, null, 2)` does.
//!
//! It serves files TypeScript wrote and Rust must rewrite byte for byte. Anything JavaScript would print differently (a float, a big or negative-zero integer, a duplicate or
//! index-like key, a lone surrogate) does not parse, so the caller leaves the command to TypeScript.

/// How deep a value may nest before it is left to TypeScript.
const DEPTH: usize = 64;

/// The most digits of an integer JavaScript prints back unchanged.
const DIGITS: usize = 15;

/// A read this port cannot serve: the caller leaves the command to TypeScript.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Unserved;

/// A JSON value with its object keys in file order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Json {
    Null,
    Bool(bool),
    /// An integer, as written.
    Int(String),
    Str(String),
    Arr(Vec<Self>),
    Obj(Vec<(String, Self)>),
}

impl Json {
    /// The value of `key` when this is an object.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Obj(fields) => fields
                .iter()
                .find(|(kind, _)| kind == key)
                .map(|(_, val)| val),
            Self::Null | Self::Bool(_) | Self::Int(_) | Self::Str(_) | Self::Arr(_) => None,
        }
    }

    /// The text when this is a string.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(src) => Some(src),
            Self::Null | Self::Bool(_) | Self::Int(_) | Self::Arr(_) | Self::Obj(_) => None,
        }
    }

    /// The fields when this is an object.
    #[must_use]
    pub fn fields(&self) -> Option<&[(String, Self)]> {
        match self {
            Self::Obj(fields) => Some(fields),
            Self::Null | Self::Bool(_) | Self::Int(_) | Self::Str(_) | Self::Arr(_) => None,
        }
    }

    /// `JSON.stringify(self, null, 2)`.
    #[must_use]
    pub fn pretty(&self) -> String {
        let mut out = String::new();
        self.write(0, &mut out);

        out
    }

    /// `JSON.stringify(self)`.
    #[must_use]
    pub fn compact(&self) -> String {
        match self {
            Self::Null => "null".to_owned(),
            Self::Bool(flag) => flag.to_string(),
            Self::Int(digits) => digits.clone(),
            Self::Str(text) => quoted(text),
            Self::Arr(items) => format!(
                "[{}]",
                items
                    .iter()
                    .map(Self::compact)
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            Self::Obj(fields) => format!(
                "{{{}}}",
                fields
                    .iter()
                    .map(|(name, val)| format!("{}:{}", quoted(name), val.compact()))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
        }
    }

    fn write(&self, indent: usize, out: &mut String) {
        let pad = |name: usize| " ".repeat(name);

        match self {
            Self::Null => out.push_str("null"),
            Self::Bool(byte) => out.push_str(if *byte { "true" } else { "false" }),
            Self::Int(name) => out.push_str(name),
            Self::Str(src) => out.push_str(&quoted(src)),
            Self::Arr(items) if items.is_empty() => out.push_str("[]"),
            Self::Obj(fields) if fields.is_empty() => out.push_str("{}"),
            Self::Arr(items) => {
                out.push_str("[\n");
                for (index, item) in items.iter().enumerate() {
                    out.push_str(&",\n".repeat(usize::from(index > 0)));
                    out.push_str(&pad(indent.saturating_add(2)));
                    item.write(indent.saturating_add(2), out);
                }
                out.push('\n');
                out.push_str(&pad(indent));
                out.push(']');
            }
            Self::Obj(fields) => {
                out.push_str("{\n");
                for (index, (kind, val)) in fields.iter().enumerate() {
                    out.push_str(&",\n".repeat(usize::from(index > 0)));
                    out.push_str(&pad(indent.saturating_add(2)));
                    out.push_str(&quoted(kind));
                    out.push_str(": ");
                    val.write(indent.saturating_add(2), out);
                }
                out.push('\n');
                out.push_str(&pad(indent));
                out.push('}');
            }
        }
    }
}

fn quoted(src: &str) -> String {
    serde_json::to_string(src).unwrap_or_default()
}

/// Parse `text`; None for malformed JSON or a value this cannot print back as JavaScript does.
#[must_use]
pub fn parse(text: &str) -> Option<Json> {
    let mut path = Parser {
        bytes: text.as_bytes(),
        text,
        at: 0,
    };
    let val = path.value(0)?;
    path.skip();

    (path.at == path.bytes.len()).then_some(val)
}

struct Parser<'a> {
    bytes: &'a [u8],
    text: &'a str,
    at: usize,
}

impl Parser<'_> {
    const fn advance(&mut self, by: usize) {
        self.at = self.at.saturating_add(by);
    }

    fn skip(&mut self) {
        while matches!(self.bytes.get(self.at), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.advance(1);
        }
    }

    fn eat(&mut self, byte: u8) -> bool {
        self.skip();
        let hit = self.bytes.get(self.at) == Some(&byte);
        if hit {
            self.advance(1);
        }

        hit
    }

    fn word(&mut self, work: &str, val: Json) -> Option<Json> {
        let end = self.at.checked_add(work.len())?;
        let hit = self.bytes.get(self.at..end)? == work.as_bytes();
        self.at = end;

        hit.then_some(val)
    }

    fn value(&mut self, depth: usize) -> Option<Json> {
        if depth > DEPTH {
            return None;
        }
        self.skip();

        match self.bytes.get(self.at)? {
            b'n' => self.word("null", Json::Null),
            b't' => self.word("true", Json::Bool(true)),
            b'f' => self.word("false", Json::Bool(false)),
            b'"' => self.string().map(Json::Str),
            b'[' => self.array(depth),
            b'{' => self.object(depth),
            _ => self.int(),
        }
    }

    fn int(&mut self) -> Option<Json> {
        let start = self.at;
        if self.bytes.get(self.at) == Some(&b'-') {
            self.advance(1);
        }
        let digits = self.at;
        while self.bytes.get(self.at).is_some_and(u8::is_ascii_digit) {
            self.advance(1);
        }
        let run = self.text.get(digits..self.at)?;
        let plain = !run.is_empty() && run.len() <= DIGITS && (run == "0" || !run.starts_with('0'));
        let negative_zero = digits > start && run == "0";

        if !plain || negative_zero || matches!(self.bytes.get(self.at), Some(b'.' | b'e' | b'E')) {
            return None;
        }

        self.text
            .get(start..self.at)
            .map(|name| Json::Int(name.to_owned()))
    }

    fn string(&mut self) -> Option<String> {
        let start = self.at;
        self.advance(1);
        loop {
            match self.bytes.get(self.at)? {
                b'"' => break,
                b'\\' => self.advance(2),
                _ => self.advance(1),
            }
        }
        self.advance(1);

        serde_json::from_str(self.text.get(start..self.at)?).ok()
    }

    fn array(&mut self, depth: usize) -> Option<Json> {
        self.advance(1);
        let mut items = Vec::new();
        if self.eat(b']') {
            return Some(Json::Arr(items));
        }
        loop {
            items.push(self.value(depth.saturating_add(1))?);
            if self.eat(b']') {
                return Some(Json::Arr(items));
            }
            if !self.eat(b',') {
                return None;
            }
        }
    }

    fn object(&mut self, depth: usize) -> Option<Json> {
        self.advance(1);
        let mut fields: Vec<(String, Json)> = Vec::new();
        if self.eat(b'}') {
            return Some(Json::Obj(fields));
        }
        loop {
            self.skip();
            if self.bytes.get(self.at) != Some(&b'"') {
                return None;
            }
            let key = self.string()?;
            if index_like(&key) || fields.iter().any(|(kind, _)| *kind == key) || !self.eat(b':') {
                return None;
            }
            fields.push((key, self.value(depth.saturating_add(1))?));
            if self.eat(b'}') {
                return Some(Json::Obj(fields));
            }
            if !self.eat(b',') {
                return None;
            }
        }
    }
}

/// A key JavaScript treats as an array index, so it moves ahead of the others in an object.
fn index_like(kind: &str) -> bool {
    !kind.is_empty()
        && kind.bytes().all(|byte| byte.is_ascii_digit())
        && (kind == "0" || !kind.starts_with('0'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn pretty_prints_as_javascript_does_and_keeps_key_order() {
        let text = "{\n  \"z\": [],\n  \"a\": {\n    \"k\": [\n      1,\n      \"x\\ty\",\n      null\n    ],\n    \"e\": {}\n  },\n  \"b\": true\n}";
        let loose = " {\"z\":[],\"a\":{\"k\":[1,\"x\\ty\",null],\"e\":{}},\"b\":true} ";

        assert_eq!(parse(loose).map(|val| val.pretty()), Some(text.to_owned()));
    }

    #[test]
    fn what_javascript_would_print_differently_does_not_parse() {
        let lone = "\"\\ud800\"";

        for text in [
            "1.5",
            "1e3",
            "-0",
            "01",
            "1234567890123456",
            "{\"1\":0}",
            "{\"a\":1,\"a\":2}",
            lone,
            "[1,]",
            "{} x",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
    }
}
