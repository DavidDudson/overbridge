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
    fn slot(&mut self, name: &str) -> Option<&mut Option<String>> {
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

    /// Whether a flag only the `check` modes take was given.
    pub(super) fn has_mode_flag(&self) -> bool {
        self.graph_build.is_some()
            || self.projects.is_some()
            || self.base.is_some()
            || self.targets.is_some()
            || self.on("only")
            || self.on("affected")
            || self.on("changed")
            || self.on("assertions")
            || self.on("pre-commit")
    }
}

/// Read what `parseArgs` (strict, positionals allowed) would, or None where it would throw or the option is not ours.
pub(super) fn read_flags(args: &[String]) -> Option<Flags> {
    let mut flags = Flags::default();
    let mut iter = args.iter();

    while let Some(arg) = iter.next() {
        match arg.strip_prefix("--") {
            Some(long) => read_long(&mut flags, long, &mut iter)?,
            None => read_short(&mut flags, arg, &mut iter)?,
        }
    }

    Some(flags)
}

type Words<'args> = std::slice::Iter<'args, String>;

/// The value of `-p a,b` or `-pa,b`, as `parseArgs` reads a short option.
fn short_value(attached: &str, iter: &mut Words<'_>) -> Option<String> {
    if attached.is_empty() {
        return iter.next().filter(|val| !is_option_like(val)).cloned();
    }

    Some(attached.to_owned())
}

/// A word with one dash: `-p`, or an option that is not ours, or a positional.
fn read_short(flags: &mut Flags, arg: &str, iter: &mut Words<'_>) -> Option<()> {
    if let Some(attached) = arg.strip_prefix("-p").filter(|_| arg.len() > 1) {
        flags.projects = Some(short_value(attached, iter)?);

        return Some(());
    }
    if arg.len() > 1 && arg.starts_with('-') {
        return None;
    }
    flags.positionals.push(arg.to_owned());

    Some(())
}

/// A word with two dashes: a boolean flag, or a string flag with its value.
fn read_long(flags: &mut Flags, long: &str, iter: &mut Words<'_>) -> Option<()> {
    let (name, inline) = match long.split_once('=') {
        Some((total, val)) => (total, Some(val.to_owned())),
        None => (long, None),
    };

    if let Some(known) = BOOLEANS.iter().find(|word| **word == name) {
        inline.is_none().then_some(())?;
        flags.on.push(known);

        return Some(());
    }
    let value = match inline {
        Some(val) => val,
        None => iter.next().filter(|val| !is_option_like(val))?.clone(),
    };
    *flags.slot(name)? = Some(value);

    Some(())
}

/// A value `parseArgs` refuses as an option's argument without `=`.
pub(super) fn is_option_like(value: &str) -> bool {
    value.len() > 1 && value.starts_with('-')
}
