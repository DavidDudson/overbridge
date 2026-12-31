//! The screensaver as a view: it owns the simulation and paints it, redrawing 30 times a second while it moves.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    Bounds, Context, Corners, IntoElement, Pixels, Point, Render, RenderImage, Rgba, Size,
    Styled as _, Task, Window, canvas, fill, px,
};
use ob_gui_api::metrics::motion;
use ob_gui_screensaver::fleet::Fleet;
use ob_gui_screensaver::sim::{Motion, Sim};
use ob_gui_screensaver::{Area, DrawList, Ink, Op, Sprite, SpriteKey, Sprites};

use crate::cache::Cache;
use crate::scale::{Grid, grid, upscale};

/// Scaled bitmaps kept, in bytes: room for every animation frame, about 50 MB at 1080p and 250 MB at 4K. A smaller cap
/// drops frames that are due again in the next cycle, so they are scaled and uploaded over and over.
const CACHE_BYTES: usize = 320 * 1024 * 1024;

pub struct Screensaver {
    sim: Sim,
    sprites: Sprites,
    scaled: Cache<(SpriteKey, u32, u8), Arc<RenderImage>>,
    size: (u32, u32),
    stepped: Instant,
    /// Dropped with the view, which stops the frames.
    _frames: Option<Task<()>>,
}

impl std::fmt::Debug for Screensaver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Screensaver")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

/// Where art pixels land in the window.
#[derive(Clone, Copy)]
struct Placed {
    origin: Point<Pixels>,
    /// Logical pixels per art pixel.
    unit: f32,
}

impl Placed {
    #[expect(
        clippy::arithmetic_side_effects,
        reason = "GPUI's pixels are floats, which do not overflow"
    )]
    fn place(self, left: i32, top: i32, width: u32, height: u32) -> Bounds<Pixels> {
        let length = |art: i64| px(whole(art) * self.unit);
        Bounds {
            origin: Point {
                x: self.origin.x + length(left.into()),
                y: self.origin.y + length(top.into()),
            },
            size: Size {
                width: length(width.into()),
                height: length(height.into()),
            },
        }
    }
}

impl Screensaver {
    /// `still` draws one frame for each fleet and runs no timer: for reduced motion and software rendering.
    #[must_use]
    pub fn new(seed: u64, window: &Window, still: bool, cx: &Context<'_, Self>) -> Self {
        let size = grid(device(window.viewport_size(), window.scale_factor())).size;
        let motion = if still { Motion::Reduced } else { Motion::Full };
        Self {
            sim: Sim::new(seed, size, motion),
            sprites: Sprites::default(),
            scaled: Cache::new(CACHE_BYTES),
            size,
            stepped: cx.background_executor().now(),
            _frames: (!still).then(|| frames(cx)),
        }
    }

    /// Name craft and mother ships, or leave them bare.
    #[must_use]
    pub fn with_labels(self, labels: bool) -> Self {
        Self {
            sim: self.sim.with_labels(labels),
            ..self
        }
    }

    pub fn sync(&mut self, fleet: &Fleet, cx: &mut Context<'_, Self>) {
        self.sim.sync(fleet);
        cx.notify();
    }

    /// The server stopped answering.
    pub fn lose(&mut self) {
        self.sim.lose();
    }

    pub fn set_reset(&mut self, reset: Option<String>) {
        self.sim.set_reset(reset);
    }

    /// Frees the bitmaps the window's atlas holds; call before dropping the view.
    pub fn release(&mut self, window: &mut Window) {
        for image in self.scaled.drain() {
            // a bitmap that was never uploaded has nothing to free
            drop(window.drop_image(image));
        }
    }

    fn advance(&mut self, cx: &mut Context<'_, Self>) {
        let now = cx.background_executor().now();
        self.sim.step(now.saturating_duration_since(self.stepped));
        self.stepped = now;
        cx.notify();
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window) {
        let sharp = window.scale_factor();
        let Grid { times, size } = grid(device(bounds.size, sharp));
        if size != self.size {
            self.size = size;
            self.sim.resize(size);
        }
        let art = Placed {
            origin: bounds.origin,
            unit: whole(i64::from(times)) / sharp,
        };
        let mut list = DrawList::default();
        self.sim.paint(&mut list, &mut self.sprites);
        self.scaled.begin_frame();
        for run in list
            .ops()
            .chunk_by(|first, next| matches!((first, next), (Op::Quad { .. }, Op::Quad { .. })))
        {
            self.paint_run(run, art, times, window);
        }
        for image in self.scaled.trim() {
            drop(window.drop_image(image));
        }
    }

    /// A run of quads shares one paint layer, so GPUI orders the run once rather than each of its hundreds of quads.
    /// Sprites stay outside one: a layer draws by texture, not in the order painted.
    fn paint_run(&mut self, run: &[Op], art: Placed, times: u32, window: &mut Window) {
        let mut paint = |window: &mut Window| {
            for op in run {
                self.paint_op(op, art, times, window);
            }
        };
        match run.first() {
            Some(Op::Quad { .. }) => window.paint_layer(paint),
            Some(Op::Sprite { .. }) | None => paint(window),
        }
    }

    fn paint_op(&mut self, op: &Op, art: Placed, times: u32, window: &mut Window) {
        match op {
            Op::Quad {
                area:
                    Area {
                        left,
                        top,
                        width,
                        height,
                    },
                ink,
            } => window.paint_quad(fill(art.place(*left, *top, *width, *height), colour(*ink))),
            Op::Sprite {
                sprite,
                left,
                top,
                alpha,
            } => {
                let image = sprite.image();
                let to = art.place(*left, *top, image.width(), image.height());
                if let Some(bitmap) = self.bitmap(sprite, times, level(*alpha)) {
                    draw(window, to, bitmap);
                }
            }
        }
    }

    /// None for an empty or invisible bitmap.
    fn bitmap(&mut self, sprite: &Sprite, times: u32, alpha: u8) -> Option<Arc<RenderImage>> {
        let art = sprite.image();
        let (width, height) = (
            art.width().saturating_mul(times),
            art.height().saturating_mul(times),
        );
        if width == 0 || height == 0 || alpha == 0 {
            return None;
        }
        let key = (sprite.key().clone(), times, alpha);
        Some(self.scaled.get_or_insert(&key, || {
            let bytes = upscale(art, times, alpha);
            let len = bytes.len();
            let buffer = image::RgbaImage::from_raw(width, height, bytes).unwrap_or_default();
            let frame = image::Frame::new(buffer);
            (Arc::new(RenderImage::new(vec![frame])), len)
        }))
    }
}

impl Render for Screensaver {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let view = cx.entity();
        canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                view.update(cx, |screensaver, _| screensaver.paint(bounds, window));
            },
        )
        .size_full()
    }
}

/// GPUI paints a bitmap with no opacity of its own, so a fade is baked into it, in few enough steps to reuse.
const fn level(alpha: u8) -> u8 {
    alpha
        .saturating_add(8)
        .saturating_div(17)
        .saturating_mul(17)
}

fn draw(window: &mut Window, to: Bounds<Pixels>, bitmap: Arc<RenderImage>) {
    // fails only for a bitmap too large for the atlas, which leaves a gap in the art
    drop(window.paint_image(to, to, Corners::default(), bitmap, 0, false));
}

fn frames(cx: &Context<'_, Screensaver>) -> Task<()> {
    cx.spawn(async move |this, cx| {
        let frame = Duration::from_millis(u64::from(motion::SCREENSAVER_FRAME_MS));
        loop {
            cx.background_executor().timer(frame).await;
            if this.update(cx, Screensaver::advance).is_err() {
                break;
            }
        }
    })
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a window's device pixels are small and not negative"
)]
fn device(size: Size<Pixels>, sharp: f32) -> (u32, u32) {
    let of = |length: Pixels| (f32::from(length) * sharp).round() as u32;
    (of(size.width), of(size.height))
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "art coordinates are far below f32's exact range"
)]
const fn whole(value: i64) -> f32 {
    value as f32
}

fn colour(ink: Ink) -> Rgba {
    let [red, green, blue, _] = ink.colour.rgba();
    let share = |byte: u8| f32::from(byte) / 255.0;
    Rgba {
        r: share(red),
        g: share(green),
        b: share(blue),
        a: share(ink.alpha),
    }
}
