use std::time::SystemTime;

use ob_bindings::{BindingPane, BindingTarget, KeyBinding, Outcome};
use ob_bindings_run::{Host, Run, Started};
use ob_cli::Env;
use ob_proto::gui::WorkRow;
use ob_worklist::row_repos;

use crate::Machine;

#[derive(Debug)]
struct Loaded {
    stamp: Option<SystemTime>,
    list: Vec<KeyBinding>,
    fault: Option<String>,
}

#[derive(Debug, Default)]
pub(crate) struct Runs {
    loaded: Option<Loaded>,
    running: Option<Run>,
    done: Option<Outcome>,
}

impl Runs {
    pub(crate) fn bindings(
        &mut self,
        env: &Env,
        reload: bool,
    ) -> (Vec<KeyBinding>, Option<String>) {
        let stamp = std::fs::metadata(env.root.join("config.yml"))
            .and_then(|meta| meta.modified())
            .ok();
        let fresh = self
            .loaded
            .as_ref()
            .is_some_and(|loaded| !reload || loaded.stamp == stamp);

        if !fresh {
            let (list, fault) = ob_bindings_run::load(&env.root, BindingPane::Tickets);

            self.loaded = Some(Loaded { stamp, list, fault });
        }

        self.loaded.as_ref().map_or_else(
            || (Vec::new(), None),
            |loaded| (loaded.list.clone(), loaded.fault.clone()),
        )
    }

    pub(crate) fn target(env: &Env, row: &WorkRow) -> BindingTarget {
        let repos: Vec<String> = row_repos(row).into_iter().map(str::to_owned).collect();

        ob_bindings_run::row_target(&env.root, &row.id, &row.url, &row.repo, &repos)
    }

    pub(crate) fn begin(
        &mut self,
        host: &Machine,
        binding: &KeyBinding,
        target: &BindingTarget,
        input: Option<&str>,
    ) {
        let host = Host {
            root: &host.env.root,
            own: &host.own,
        };

        self.done = None;

        match ob_bindings_run::start(host, binding, target, input) {
            Started::Done(done) => self.done = Some(done),
            Started::Running(run) => self.running = Some(run),
        }
    }

    pub(crate) fn poll(&mut self) -> Option<Outcome> {
        if let Some(done) = self.done.take() {
            return Some(done);
        }

        let done = self.running.as_mut()?.poll()?;

        self.running = None;

        Some(done)
    }
}
