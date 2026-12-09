//! The deadline, looked at while hayro interprets a page: it has no bound of its own, and no way to
//! be stopped but to unwind from what it calls.

use std::cell::Cell;
use std::panic::resume_unwind;

use hayro_interpret::font::GlyphRun;
use hayro_interpret::hayro_syntax::object::Dict;
use hayro_interpret::kurbo::{BezPath, Rect};
use hayro_interpret::{
    BlendMode, ClipPath, Device, DrawMode, DrawProps, Image, ImageDrawProps, SoftMask,
};
use sealwax_core::Limits;

/// How many things are drawn between two looks at the clock.
const DRAWN: u64 = 16;

/// What leaves the interpreter: not a failure, so no message is written for it.
struct Stopped;

/// Leave the interpreter, for the `catch_unwind` around it. Where a panic ends the process, as in a
/// browser, this does nothing.
#[doc(hidden)]
pub fn stop_interpreting() {
    if cfg!(panic = "unwind") {
        resume_unwind(Box::new(Stopped));
    }
}

/// The clock, as a page is interpreted.
#[doc(hidden)]
#[derive(Debug)]
pub struct Clock {
    limits: Limits,
    drawn: Cell<u64>,
}

impl Clock {
    #[must_use]
    pub fn new(limits: &Limits) -> Self {
        Self {
            limits: *limits,
            drawn: Cell::new(0),
        }
    }

    /// How many times it was looked at.
    #[must_use]
    pub fn looks(&self) -> u64 {
        self.drawn.get()
    }

    /// Leave the interpreter once the deadline has passed: [`Limits::check_time`] tells it then.
    pub fn look(&self) {
        let drawn = self.drawn.get();
        self.drawn.set(drawn.wrapping_add(1));
        if drawn.is_multiple_of(DRAWN) && self.limits.check_time().is_err() {
            stop_interpreting();
        }
    }
}

/// A device that leaves the interpreter once the deadline has passed.
pub(crate) struct Timed<'d, D: ?Sized> {
    device: &'d mut D,
    clock: Clock,
}

impl<'d, D: ?Sized> Timed<'d, D> {
    pub(crate) fn new(device: &'d mut D, limits: &Limits) -> Self {
        Self {
            device,
            clock: Clock::new(limits),
        }
    }
}

impl<'a, D: Device<'a> + ?Sized> Device<'a> for Timed<'_, D> {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, draw_mode: &DrawMode) {
        self.clock.look();
        self.device.draw_path(path, props, draw_mode);
    }

    fn push_clip_path(&mut self, clip_path: &ClipPath) {
        self.clock.look();
        self.device.push_clip_path(clip_path);
    }

    fn push_clip_rect(&mut self, rect: &Rect) {
        self.clock.look();
        self.device.push_clip_rect(rect);
    }

    fn push_transparency_group(
        &mut self,
        opacity: f32,
        mask: Option<SoftMask<'a>>,
        blend_mode: BlendMode,
        isolated: bool,
        knockout: bool,
    ) {
        self.clock.look();
        self.device
            .push_transparency_group(opacity, mask, blend_mode, isolated, knockout);
    }

    fn draw_glyph_run(
        &mut self,
        glyph_run: &GlyphRun<'_, 'a>,
        props: DrawProps<'a>,
        draw_mode: &DrawMode,
    ) {
        self.clock.look();
        self.device.draw_glyph_run(glyph_run, props, draw_mode);
    }

    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        self.clock.look();
        self.device.draw_image(image, props);
    }

    fn pop_clip(&mut self) {
        self.device.pop_clip();
    }

    fn pop_transparency_group(&mut self) {
        self.device.pop_transparency_group();
    }

    fn draw_rect(&mut self, rect: &Rect, props: DrawProps<'a>, draw_mode: &DrawMode) {
        self.clock.look();
        self.device.draw_rect(rect, props, draw_mode);
    }

    fn begin_marked_content(&mut self, tag: &[u8], properties: Option<&Dict<'_>>) {
        self.clock.look();
        self.device.begin_marked_content(tag, properties);
    }

    fn end_marked_content(&mut self) {
        self.device.end_marked_content();
    }
}
