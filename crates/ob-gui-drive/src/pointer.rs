//! A virtual pointer of the compositor. It lives as long as the run: the compositor hides the cursor once no pointer is left.

use std::time::Instant;

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_pointer, wl_registry};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, delegate_noop};
use wayland_protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1 as Manager;
use wayland_protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1 as Device;

use crate::script::{Button, Point};

/// Linux input codes of `input-event-codes.h`.
const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const BTN_MIDDLE: u32 = 0x112;
/// The distance one wheel notch scrolls.
const NOTCH: f64 = 15.0;

struct State;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(State: Manager);
delegate_noop!(State: Device);

pub(crate) struct Pointer {
    queue: EventQueue<State>,
    device: Device,
    size: (u32, u32),
    begun: Instant,
}

impl Pointer {
    /// Connects to `WAYLAND_DISPLAY`, for an output of `size`.
    pub(crate) fn connect(size: (u32, u32)) -> Result<Self, String> {
        let connection = Connection::connect_to_env().map_err(|why| why.to_string())?;
        let (globals, queue) =
            registry_queue_init::<State>(&connection).map_err(|why| why.to_string())?;
        let manager: Manager = globals
            .bind(&queue.handle(), 1..=2, ())
            .map_err(|why| format!("the compositor takes no virtual pointer: {why}"))?;
        let device = manager.create_virtual_pointer(None, &queue.handle(), ());
        Ok(Self {
            queue,
            device,
            size,
            begun: Instant::now(),
        })
    }

    fn time(&self) -> u32 {
        u32::try_from(self.begun.elapsed().as_millis()).unwrap_or(u32::MAX)
    }

    fn send(&mut self) -> Result<(), String> {
        self.device.frame();
        self.queue
            .roundtrip(&mut State)
            .map(drop)
            .map_err(|why| why.to_string())
    }

    pub(crate) fn motion(&mut self, to: Point) -> Result<(), String> {
        let (width, height) = self.size;
        self.device
            .motion_absolute(self.time(), to.x, to.y, width, height);
        self.send()
    }

    pub(crate) fn button(&mut self, button: Button, down: bool) -> Result<(), String> {
        let code = match button {
            Button::Left => BTN_LEFT,
            Button::Right => BTN_RIGHT,
            Button::Middle => BTN_MIDDLE,
        };
        let state = if down {
            wl_pointer::ButtonState::Pressed
        } else {
            wl_pointer::ButtonState::Released
        };
        self.device.button(self.time(), code, state);
        self.send()
    }

    pub(crate) fn scroll(&mut self, notches: i32) -> Result<(), String> {
        self.device.axis_source(wl_pointer::AxisSource::Wheel);
        self.device.axis_discrete(
            self.time(),
            wl_pointer::Axis::VerticalScroll,
            NOTCH * f64::from(notches),
            notches,
        );
        self.send()
    }
}
