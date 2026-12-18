//! Runs the effects of [`Host`] against an injected process and surface.
//!
//! The state machine decides; the [`Driver`] does: a Launch starts the process, a Terminate ends it, a Reveal or
//! Conceal asks the surface (the compositor adapter) to show or hide the window. A launch that fails resets the
//! machine, and a tick notices a process that died without being asked.

use thiserror::Error;

use crate::config::BrowserConfig;
use crate::host::{Effect, Event, Host, Phase};

/// A browser process could not be started.
#[derive(Debug, Error, PartialEq, Eq)]
#[error("browser did not start: {0}")]
pub struct ProcessError(pub String);

/// The browser process: started, asked about and ended.
pub trait Process {
    /// Starts the browser; its pid.
    ///
    /// # Errors
    ///
    /// The program could not be spawned.
    fn launch(&mut self) -> Result<u32, ProcessError>;
    /// The process is still running.
    fn alive(&mut self, pid: u32) -> bool;
    /// Ends the whole process tree, politely first, and returns once it is gone or the grace has run out.
    fn terminate(&mut self, pid: u32);
}

/// Where the browser window is shown: over the diff slot or out of the way.
pub trait Surface {
    fn reveal(&mut self);
    fn conceal(&mut self);
}

/// One workspace's browser.
#[derive(Debug)]
pub struct Driver<P, S> {
    host: Host,
    process: P,
    surface: S,
    pid: Option<u32>,
}

impl<P: Process, S: Surface> Driver<P, S> {
    #[must_use]
    pub const fn new(config: BrowserConfig, process: P, surface: S) -> Self {
        Self {
            host: Host::new(config),
            process,
            surface,
            pid: None,
        }
    }

    #[must_use]
    pub const fn phase(&self) -> Phase {
        self.host.phase()
    }

    #[must_use]
    pub const fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// Applies `event` and runs the effect it asks for.
    ///
    /// # Errors
    ///
    /// The browser could not be started; the machine is back to Closed.
    pub fn handle(&mut self, event: Event, now_ms: u64) -> Result<(), ProcessError> {
        match self.host.step(event, now_ms) {
            Some(Effect::Launch) => match self.process.launch() {
                Ok(pid) => self.pid = Some(pid),
                Err(error) => {
                    self.host.step(Event::Crashed, now_ms);
                    return Err(error);
                }
            },
            Some(Effect::Reveal) => self.surface.reveal(),
            Some(Effect::Conceal) => self.surface.conceal(),
            Some(Effect::Terminate) => {
                if let Some(pid) = self.pid.take() {
                    self.process.terminate(pid);
                }
            }
            None => {
                if event == Event::Crashed
                    && let Some(pid) = self.pid.take()
                {
                    // the leader is gone; its helpers are not
                    self.process.terminate(pid);
                }
            }
        }
        Ok(())
    }

    /// Time passed: a process that died unasked is a crash, anything else is a plain tick.
    ///
    /// # Errors
    ///
    /// Never, today; kept so a tick can grow a fallible effect without a signature change.
    pub fn tick(&mut self, now_ms: u64) -> Result<(), ProcessError> {
        let gone = self.pid.is_some_and(|pid| !self.process.alive(pid));

        self.handle(if gone { Event::Crashed } else { Event::Tick }, now_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::BrowserMode;
    use std::cell::RefCell;
    use std::rc::Rc;

    type Log = Rc<RefCell<Vec<String>>>;

    struct FakeProcess {
        log: Log,
        fail: bool,
        alive: Rc<RefCell<bool>>,
    }

    impl Process for FakeProcess {
        fn launch(&mut self) -> Result<u32, ProcessError> {
            self.log.borrow_mut().push("launch".to_owned());
            if self.fail {
                Err(ProcessError("no such program".to_owned()))
            } else {
                Ok(42)
            }
        }

        fn alive(&mut self, _pid: u32) -> bool {
            *self.alive.borrow()
        }

        fn terminate(&mut self, pid: u32) {
            self.log.borrow_mut().push(format!("terminate {pid}"));
        }
    }

    struct FakeSurface(Log);

    impl Surface for FakeSurface {
        fn reveal(&mut self) {
            self.0.borrow_mut().push("reveal".to_owned());
        }

        fn conceal(&mut self) {
            self.0.borrow_mut().push("conceal".to_owned());
        }
    }

    fn driver(fail: bool) -> (Driver<FakeProcess, FakeSurface>, Log, Rc<RefCell<bool>>) {
        let log = Log::default();
        let alive = Rc::new(RefCell::new(true));
        let config = BrowserConfig {
            mode: BrowserMode::Manual,
            idle_close_minutes: 10,
            ..BrowserConfig::default()
        };
        let process = FakeProcess {
            log: Rc::clone(&log),
            fail,
            alive: Rc::clone(&alive),
        };

        (
            Driver::new(config, process, FakeSurface(Rc::clone(&log))),
            log,
            alive,
        )
    }

    #[test]
    fn open_show_hide_and_idle_close_run_their_effects_in_order() {
        let (mut driver, log, _alive) = driver(false);

        driver.handle(Event::Open, 0).unwrap();
        driver.handle(Event::Ready, 400).unwrap();
        driver.handle(Event::Hide, 1_000).unwrap();
        driver.tick(1_000 + 600_000).unwrap();

        assert_eq!(
            *log.borrow(),
            ["launch", "reveal", "conceal", "terminate 42"]
        );
        assert_eq!((driver.phase(), driver.pid()), (Phase::Closed, None));
    }

    #[test]
    fn a_launch_that_fails_leaves_the_machine_closed_and_the_next_open_retries() {
        let (mut driver, log, _alive) = driver(true);

        assert_eq!(
            driver.handle(Event::Open, 0),
            Err(ProcessError("no such program".to_owned()))
        );
        assert_eq!((driver.phase(), driver.pid()), (Phase::Closed, None));
        driver.handle(Event::Open, 1).unwrap_err();

        assert_eq!(*log.borrow(), ["launch", "launch"]);
    }

    #[test]
    fn a_process_that_dies_unasked_is_a_crash_and_its_group_is_cleaned_up() {
        let (mut driver, log, alive) = driver(false);

        driver.handle(Event::Open, 0).unwrap();
        driver.handle(Event::Ready, 10).unwrap();
        *alive.borrow_mut() = false;
        driver.tick(20).unwrap();

        assert_eq!(*log.borrow(), ["launch", "reveal", "terminate 42"]);
        assert_eq!((driver.phase(), driver.pid()), (Phase::Closed, None));
    }
}
