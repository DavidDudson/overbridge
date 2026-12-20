//! The flags of `check` and `shell`, read as `parseArgs` of `src/main.ts` reads them.

const BOOLEANS: [&str; 8] = [
    "force",
    "fresh",
    "quiet",
    "only",
    "affected",
    "changed",
    "assertions",
    "pre-commit",
];

#[derive(Default)]
pub(super) struct Flags {
    pub(super) ws: Option<String>,
    pub(super) dir: Option<String>,
    pub(super) timeout: Option<String>,
    pub(super) tail: Option<String>,
    pub(super) grep: Option<String>,
    pub(super) graph_build: Option<String>,
    pub(super) projects: Option<String>,
    pub(super) base: Option<String>,
    pub(super) targets: Option<String>,
    /// The boolean flags that were given.
    pub(super) on: Vec<&'static str>,
    pub(super) positionals: Vec<String>,
}

impl Flags {
    /// The string flag `name`, none when it is not one.
    fn slot(&mut self, name: &str, command: Command) -> Option<&mut Option<String>> {
        if command == Command::Shell && !matches!(name, "ws" | "dir") {
            return None;
        }
        match name {
            "ws" => Some(&mut self.ws),
            "dir" => Some(&mut self.dir),
            "timeout-seconds" => Some(&mut self.timeout),
            "tail" => Some(&mut self.tail),
            "grep" => Some(&mut self.grep),
            "graph-build" => Some(&mut self.graph_build),
            "projects" => Some(&mut self.projects),
            "base" => Some(&mut self.base),
            "targets" => Some(&mut self.targets),
            _ => None,
        }
    }

    /// Whether the boolean flag `name` was given.
    pub(super) fn on(&self, name: &str) -> bool {
        self.on.contains(&name)
    }
}

/// Which command's options are read: `shell` takes only `--ws` and `--dir`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Command {
    Check,
    Shell,
}

/// What `parseArgs` (strict, positionals allowed) reads, or the text it throws.
pub(super) fn read_flags(args: &[String], command: Command) -> Result<Flags, String> {
    let mut flags = Flags::default();
    let mut iter = args.iter();

    while let Some(arg) = iter.next() {
        match arg.strip_prefix("--") {
            Some(long) => read_long(&mut flags, long, arg, command, &mut iter)?,
            None => read_short(&mut flags, arg, command, &mut iter)?,
        }
    }

    Ok(flags)
}

type Words<'args> = std::slice::Iter<'args, String>;

const POSITIONAL_HINT: &str = "To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"";

fn unknown(shown: &str) -> String {
    format!("Unknown option '{shown}'. {POSITIONAL_HINT}{shown}\"")
}

fn missing(shown: &str) -> String {
    format!("Option '{shown} <value>' argument missing")
}

fn ambiguous(name: &str, example: &str) -> String {
    format!(
        "Option '{name}' argument is ambiguous.\nDid you forget to specify the option argument for '{name}'?\nTo specify an option argument starting with a dash use {example}."
    )
}

/// The value of `-p a,b` or `-pa,b`, as `parseArgs` reads a short option.
fn short_value(attached: &str, iter: &mut Words<'_>) -> Result<String, String> {
    if !attached.is_empty() {
        return Ok(attached.to_owned());
    }
    match iter.next() {
        None => Err(missing("-p, --projects")),
        Some(next) if is_option_like(next) => Err(ambiguous("-p", "'--projects=-XYZ' or '-p-XYZ'")),
        Some(next) => Ok(next.clone()),
    }
}

/// A word with one dash: `-p`, or an option that is not ours, or a positional.
fn read_short(
    flags: &mut Flags,
    arg: &str,
    command: Command,
    iter: &mut Words<'_>,
) -> Result<(), String> {
    if command == Command::Check
        && let Some(attached) = arg.strip_prefix("-p").filter(|_| arg.len() > 1)
    {
        flags.projects = Some(short_value(attached, iter)?);

        return Ok(());
    }
    if arg.len() > 1 && arg.starts_with('-') {
        let mut letters = arg.chars().skip(1);
        let first = letters.next().map_or_default(String::from);

        // a group of short options names its first letter, a lone one the whole word
        return Err(if letters.next().is_some() {
            unknown(&first)
        } else {
            unknown(arg)
        });
    }
    flags.positionals.push(arg.to_owned());

    Ok(())
}

/// A word with two dashes: a boolean flag, or a string flag with its value.
fn read_long(
    flags: &mut Flags,
    long: &str,
    whole: &str,
    command: Command,
    iter: &mut Words<'_>,
) -> Result<(), String> {
    let (name, inline) = match long.split_once('=') {
        Some((total, val)) => (total, Some(val.to_owned())),
        None => (long, None),
    };
    let shown = format!("--{name}");

    if command == Command::Check
        && let Some(known) = BOOLEANS.iter().find(|word| **word == name)
    {
        if inline.is_some() {
            return Err(format!("Option '{shown}' does not take an argument"));
        }
        flags.on.push(known);

        return Ok(());
    }
    let Some(slot) = flags.slot(name, command) else {
        return Err(unknown(if name.is_empty() { whole } else { &shown }));
    };
    let value = match inline {
        Some(val) => val,
        None => match iter.next() {
            None => return Err(missing(&shown)),
            Some(next) if is_option_like(next) => {
                return Err(ambiguous(&shown, &format!("'{shown}=-XYZ'")));
            }
            Some(next) => next.clone(),
        },
    };
    *slot = Some(value);

    Ok(())
}

/// A value `parseArgs` refuses as an option's argument without `=`.
pub(super) fn is_option_like(value: &str) -> bool {
    value.len() > 1 && value.starts_with('-')
}
