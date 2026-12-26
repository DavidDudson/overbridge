//! The root config's `bindings` block: read at start and when the file changes, listed in the help panel.

use std::path::{Path, PathBuf};

use ob_bindings::{BindingPane, KeyBinding, pane_bindings};
use ob_sidebar::{BoundKeys, HelpEntry};
use serde_json::Value;

/// Reads the block; the error is why it failed. A file with no block gives none.
type Load<'a> = dyn Fn(&Path) -> Result<Option<Value>, String> + 'a;
type Stamp<'a> = dyn Fn(&Path) -> Option<f64> + 'a;
/// Whether the file has a top-level `bindings:` key.
type HasBlock<'a> = dyn Fn(&Path) -> bool + 'a;

pub struct Reads<'a> {
    pub load: Box<Load<'a>>,
    pub mtime: Box<Stamp<'a>>,
    /// Read only after a failed load.
    pub has_block: Box<HasBlock<'a>>,
}

impl std::fmt::Debug for Reads<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Reads").finish_non_exhaustive()
    }
}

/// A config that does not load leaves no bindings; if the file has a `bindings` block, the fault says why in one line.
pub struct BindingSource<'a> {
    file: PathBuf,
    reads: Reads<'a>,
    current: Option<Value>,
    seen: Option<f64>,
    fault: Option<String>,
}

impl std::fmt::Debug for BindingSource<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("BindingSource")
            .field("file", &self.file)
            .finish_non_exhaustive()
    }
}

impl<'a> BindingSource<'a> {
    /// Reads `file` now.
    #[must_use]
    pub fn new(file: PathBuf, reads: Reads<'a>) -> Self {
        let mut source = Self {
            file,
            reads,
            current: None,
            seen: None,
            fault: None,
        };

        source.reload();

        source
    }

    /// Re-reads a changed file; returns the read error.
    pub fn reload(&mut self) -> Option<String> {
        let stamp = (self.reads.mtime)(&self.file);

        if stamp.is_some() && stamp == self.seen {
            return self.fault.clone();
        }

        self.seen = stamp;
        self.fault = None;
        self.current = None;

        if stamp.is_some() {
            match (self.reads.load)(&self.file) {
                Ok(block) => self.current = block,
                Err(why) if (self.reads.has_block)(&self.file) => {
                    self.fault = Some(fault_line(&why, &self.file));
                }
                Err(_) => {}
            }
        }

        self.fault.clone()
    }

    #[must_use]
    pub const fn bindings(&self) -> Option<&Value> {
        self.current.as_ref()
    }

    /// As one line.
    #[must_use]
    pub fn fault(&self) -> Option<&str> {
        self.fault.as_deref()
    }

    pub fn sidebar_after_reload(&mut self) -> (Vec<KeyBinding>, Option<String>) {
        let fault = self.reload();

        (pane_bindings(self.bindings(), BindingPane::Sidebar), fault)
    }
}

/// Whether `text` has a top-level `bindings:` key.
#[must_use]
pub fn has_bindings_block(text: &str) -> bool {
    text.lines().any(|line| {
        line.strip_prefix("bindings")
            .is_some_and(|rest| rest.trim_start().starts_with(':'))
    })
}

/// Replaces each whitespace run holding a newline with `; `.
fn join_lines(text: &str) -> String {
    let mut out = String::new();
    let mut run = String::new();

    for letter in text.chars() {
        if letter.is_whitespace() {
            run.push(letter);
        } else {
            flush(&mut out, &mut run);
            out.push(letter);
        }
    }

    flush(&mut out, &mut run);

    out
}

fn flush(out: &mut String, run: &mut String) {
    out.push_str(if run.contains('\n') { "; " } else { run });
    run.clear();
}

/// Each run of control characters becomes one space; the ends are trimmed.
fn flat_line(text: &str) -> String {
    let mut out = String::new();
    let mut gap = false;

    for letter in text.chars() {
        if letter.is_control() && u32::from(letter) <= 0x7f {
            gap = true;
        } else {
            if gap {
                out.push(' ');
                gap = false;
            }

            out.push(letter);
        }
    }

    if gap {
        out.push(' ');
    }

    out.trim().to_owned()
}

/// One line, naming the file by its base name.
#[must_use]
pub fn fault_line(message: &str, file: &Path) -> String {
    let full = file.display().to_string();
    let base = file
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let named = if full.is_empty() {
        message.to_owned()
    } else {
        message.replace(&full, &base)
    };

    format!("Bindings not loaded: {}", flat_line(&join_lines(&named)))
}

fn entries(list: &[KeyBinding]) -> Vec<HelpEntry> {
    list.iter()
        .map(|binding| HelpEntry {
            key: binding.key.clone(),
            word: binding.label.clone(),
        })
        .collect()
}

/// Help panel keys: Tickets and Pull Requests ones by pane, and the sidebar's own.
#[must_use]
pub fn bound_keys(bindings: Option<&Value>) -> BoundKeys {
    let mut bound = BoundKeys::default();

    for (name, pane) in [
        ("worklist", BindingPane::Tickets),
        ("prs", BindingPane::Prs),
    ] {
        let listed = entries(&pane_bindings(bindings, pane));

        if !listed.is_empty() {
            bound.panes.insert(name.to_owned(), listed);
        }
    }

    bound.sidebar = entries(&pane_bindings(bindings, BindingPane::Sidebar));

    bound
}
