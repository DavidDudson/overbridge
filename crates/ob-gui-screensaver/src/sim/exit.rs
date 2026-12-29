//! How a craft leaves: into the black hole when merged, adrift when closed, and otherwise it just fades.

use std::time::Duration;

use crate::pen::Point;

/// Seconds a fall takes, and the gap between one craft of an armada starting and the next.
const FALL: f64 = 4.5;
pub(super) const STAGGER: f64 = 0.4;
/// The share of a cast off craft's drift that passes each second.
const DRIFT: f64 = 0.14;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Way {
    Fall,
    CastOff,
    Fade,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Exit {
    pub(super) way: Way,
    /// Below zero while it waits its turn.
    age: f64,
    from: Point,
    heading: f64,
}

/// Where a leaving craft is.
#[derive(Clone, Copy, Debug)]
pub(super) struct Pose {
    pub(super) at: Point,
    pub(super) angle: f64,
}

impl Exit {
    pub(super) const fn new(way: Way, from: Point, heading: f64, delay: Duration) -> Self {
        Self {
            way,
            age: -delay.as_secs_f64(),
            from,
            heading,
        }
    }

    pub(super) fn older(self, dt: f64) -> Self {
        Self {
            age: self.age + dt,
            ..self
        }
    }

    /// From 0 as it starts to leave to 1 when it is gone.
    pub(super) fn part(self) -> f64 {
        let part = match self.way {
            Way::Fall => self.age / FALL,
            Way::CastOff => self.age * DRIFT,
            Way::Fade => self.age / super::FADE,
        };
        part.clamp(0.0, 1.0)
    }

    /// Spiralling into `hole`, or drifting away from it across a screen `width` wide.
    pub(super) fn pose(self, hole: Point, width: f64) -> Pose {
        let part = self.part();
        let (across, down) = (self.from.across - hole.across, self.from.down - hole.down);
        let (reach, bearing) = (across.hypot(down), down.atan2(across));
        match self.way {
            Way::Fall if part > 0.0 => {
                let radius = reach * (1.0 - part).powf(1.1);
                let turn = bearing + part * part * 7.0;
                let (sin, cos) = turn.sin_cos();
                Pose {
                    at: hole.moved(cos * radius, sin * radius * (1.0 - 0.6 * part)),
                    angle: turn + 1.9,
                }
            }
            Way::CastOff => Pose {
                at: self.from.toward(bearing, part * width * 0.6),
                angle: self.heading + part * 2.6,
            },
            Way::Fall | Way::Fade => Pose {
                at: self.from,
                angle: self.heading,
            },
        }
    }
}
