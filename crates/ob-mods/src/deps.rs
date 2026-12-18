//! What the mods commands run on: the folder, the process runner and where lines go.

use std::path::Path;

use crate::runner::Runner;

/// The mods folder and the things the commands call out to.
#[derive(Clone, Copy)]
pub(crate) struct Deps<'deps> {
    /// The user's mods folder.
    pub(crate) dir: &'deps Path,
    /// The bundled mods folder `ls` also lists; none lists only the user's mods.
    pub(crate) bundled: Option<&'deps Path>,
    /// False when the root config's `bundled-mods` turns them off; `ls` then shows each as not loaded.
    pub(crate) bundled_enabled: bool,
    /// Runs `git` and `claude`.
    pub(crate) runner: &'deps dyn Runner,
    /// Prints one line to stdout.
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
