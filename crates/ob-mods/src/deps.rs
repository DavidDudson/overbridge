use std::path::Path;

use crate::runner::Runner;

#[derive(Clone, Copy)]
pub(crate) struct Deps<'deps> {
    pub(crate) dir: &'deps Path,
    /// `ls` also lists these; none lists only the user's mods.
    pub(crate) bundled: Option<&'deps Path>,
    /// From the root config's `bundled-mods`; when false `ls` shows each as not loaded.
    pub(crate) bundled_enabled: bool,
    /// The root config's `mods-off`.
    pub(crate) off: &'deps [String],
    /// Runs `git` and `claude`.
    pub(crate) runner: &'deps dyn Runner,
    pub(crate) out: &'deps dyn Fn(&str),
}

impl std::fmt::Debug for Deps<'_> {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("Deps")
            .field("dir", &self.dir)
            .finish_non_exhaustive()
    }
}

impl Deps<'_> {
    pub(crate) fn run(&self, cmd: &[&str], cwd: Option<&Path>) -> crate::runner::Run {
        let owned: Vec<String> = cmd.iter().map(|word| (*word).to_owned()).collect();

        self.runner.run(&owned, cwd)
    }

    pub(crate) fn say(&self, line: &str) {
        (self.out)(line);
    }
}
