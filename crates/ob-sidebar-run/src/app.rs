//! The pane loop's adapter: one terminal input into the sidebar's pane, one tick into a poll, one draw into the rows.

use std::cell::RefCell;

use ob_pane::{Flow, Input as TermInput, Pane as TermPane, Size};
use ob_sidebar::{
    CardView, Chunk, Faults, Footer, HelpGroup, Hours, Input, Model, Pace, Paint, Pane, PaneHost,
    Scene, Screen, SidebarSort, animate,
};

#[derive(Debug, Clone, Default)]
pub struct Looks {
    pub sort: Option<SidebarSort>,
    pub grouping: Option<String>,
    pub hidden: Option<usize>,
    pub version: String,
    /// Local offset from UTC in minutes.
    pub offset_min: f64,
    pub pace: Pace,
    /// Why a setting was not taken; an idle footer shows it after the poll's faults.
    pub setting_fault: Option<String>,
}

/// What the pane polls.
pub trait Poll {
    type State: Clone + std::fmt::Debug;

    fn initial(&self) -> Model<Self::State>;
    fn poll(&mut self, last: &Model<Self::State>) -> Model<Self::State>;
    fn holds(&self, state: &Self::State) -> Vec<String>;
    /// Reorders and trims after a key, with no new read.
    fn rearrange(&mut self, model: &mut Model<Self::State>);
}

pub trait Look {
    /// Epoch milliseconds.
    fn now_ms(&self) -> f64;
    /// `expanded` draws this pane's own card in full.
    fn view(&self, expanded: bool) -> CardView;
    /// The sort, group view and version of a draw `width` columns wide.
    fn looks(&self, width: usize) -> Looks;
    fn help(&self) -> Vec<HelpGroup>;
}

/// What the multiplexer and the commands the keys started report back.
pub trait Settled {
    /// A held digit is dropped when the focused tab changed some other way.
    fn focused(&self) -> Option<String>;
    /// Each footer is reported once.
    fn finished(&mut self) -> Option<Footer>;
}

/// Everything the pane reads of the world and the commands its keys run.
pub trait World: PaneHost + Poll + Look + Settled {}

impl<T: PaneHost + Poll + Look + Settled> World for T {}

/// The sidebar pane of one tab.
#[derive(Debug)]
pub struct App<W: World> {
    world: W,
    own: String,
    model: Model<<W as Poll>::State>,
    pane: RefCell<Pane>,
    screen: RefCell<Screen>,
    held: String,
}

fn convert(input: &TermInput) -> Input {
    match input {
        TermInput::Key(key) => Input::Key { key: key.clone() },
        TermInput::Click { col, row } => Input::Click {
            col: *col,
            row: *row,
        },
    }
}

impl<W: World> App<W> {
    #[must_use]
    pub fn new(world: W, own: &str) -> Self {
        let model = world.initial();

        Self {
            world,
            own: own.to_owned(),
            model,
            pane: RefCell::default(),
            screen: RefCell::default(),
            held: String::new(),
        }
    }

    fn refresh(&mut self) {
        self.model = self.world.poll(&self.model);

        if let Some(footer) = self.world.finished() {
            self.pane.borrow_mut().show(footer);
        }
    }

    /// The world, for what runs after the pane closes.
    #[must_use]
    pub fn into_world(self) -> W {
        self.world
    }
}

impl<W: World> TermPane for App<W> {
    fn render(&self, size: Size) -> Vec<String> {
        let looks = self.world.looks(size.width);
        let view = self.world.view(self.pane.borrow().expanded());
        let help = self.world.help();
        let fault = self
            .model
            .fault
            .as_deref()
            .or(self.model.decor_error.as_deref())
            .or(self.model.error_hint.as_deref())
            .or(looks.setting_fault.as_deref());
        let now_ms = self.world.now_ms();
        let list = animate(&self.model.list, now_ms, looks.pace);
        let paint = Paint {
            list: &list,
            own: &self.own,
            height: size.height,
            width: size.width,
            now_ms,
            limits: self.model.limits.as_ref(),
            hours: Hours {
                working: self.model.working_hours.as_ref(),
                offset_min: looks.offset_min,
            },
            finished: &self.model.finished,
            version: &looks.version,
            view: &view,
            sort: looks.sort.as_ref(),
            grouping: looks.grouping.as_deref(),
            hidden: looks.hidden,
            faults: Faults {
                input: None,
                poll: fault,
            },
            help: &help,
        };

        self.screen
            .borrow_mut()
            .paint(&mut self.pane.borrow_mut(), &paint)
    }

    fn on_input(&mut self, input: &TermInput, size: Size) -> Flow {
        let holds = self.world.holds(&self.model.state);
        let screen = self.screen.borrow();
        let scene = Scene {
            list: &self.model.list,
            own: &self.own,
            height: size.height,
            layout: screen.layout(),
            holds: &holds,
            now_ms: self.world.now_ms(),
        };
        let chunk = self
            .pane
            .borrow_mut()
            .on_chunk(&[convert(input)], &scene, &mut self.world);

        drop(screen);
        self.world.rearrange(&mut self.model);

        if matches!(chunk, Chunk::Quit) {
            return Flow::Quit;
        }

        Flow::Stay
    }

    fn work(&mut self) {}

    fn tick(&mut self) {
        self.refresh();

        // a digit held through a whole tick is the number of the tab to go to
        let waiting = self.pane.borrow().pending().to_owned();

        if !waiting.is_empty() && waiting == self.held {
            let holds = self.world.holds(&self.model.state);
            let focused = self.world.focused();
            let screen = self.screen.borrow();
            let scene = Scene {
                list: &self.model.list,
                own: &self.own,
                height: 0,
                layout: screen.layout(),
                holds: &holds,
                now_ms: self.world.now_ms(),
            };

            self.pane
                .borrow_mut()
                .commit(&scene, focused.as_deref(), &mut self.world);
        }

        self.held = self.pane.borrow().pending().to_owned();
    }

    fn woken(&mut self) {
        // a hidden tab waits for its timer: a change is read when shown, and a hidden poll costs the same
        let hidden = self
            .world
            .focused()
            .is_some_and(|focused| focused != self.own);

        if !hidden {
            self.refresh();
        }
    }
}
