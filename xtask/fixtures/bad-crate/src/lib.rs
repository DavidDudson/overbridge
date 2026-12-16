//! Violates one rule per gate: fmt, clippy, doc, deny (banned dep) and machete (unused dep).
//! See [`missing_target`].

pub fn   parse(input: &str) -> u32 {
    input.parse().unwrap()
}

pub fn widen(n: u32) -> u64 {
    n as _
}

pub fn append(out: &mut String) {
    out.push_str(&format!("{}", 1));
}

pub fn both(a: bool, b: bool) -> u8 {
    u8::from(a) + u8::from(b)
}

pub fn many(a: u8, b: u8, c: u8, d: u8, e: u8, f: u8, g: u8) -> u8 {
    a + b + c + d + e + f + g
}

pub fn make() -> std::io::Result<()> {
    std::fs::create_dir("x")
}

pub const fn suffixed() -> u8 {
    1u8
}
