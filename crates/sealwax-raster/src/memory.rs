//! What drawing a page takes, read before it is drawn: the renderer has no bounds of its own.
//!
//! The renderer keeps all it draws until the page is done: the pixels of every image, at the size
//! it shows, and of every pattern, over the area it paints, each time one is drawn, the soft
//! masks, and the outlines; it holds a moment the dashes of a dashed line. A page is therefore
//! interpreted a first time with a [`Meter`], which adds these up as the renderer would and draws
//! nothing; the only images it decodes are stencils, whose paint cannot be read otherwise. The
//! bytes are measured on hayro 0.10, rounded up.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::rc::Rc;
use std::time::Duration;

use hayro::hayro_interpret::encode::{EncodedShadingType, texture_dimensions};
use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_syntax::object::{ObjectIdentifier, Stream};
use hayro::hayro_interpret::hayro_syntax::page::Page;
use hayro::hayro_interpret::pattern::{Pattern, ShadingPattern, TilingPattern};
use hayro::hayro_interpret::shading::ShadingType;
use hayro::hayro_interpret::util::x_y_advances;
use hayro::hayro_interpret::{
    BlendMode, CacheKey as _, ClipPath, Context, Device, DrawMode, DrawProps, Image,
    ImageDrawProps, InterpreterCache, InterpreterSettings, Paint, SoftMask, StencilImage,
    StrokeProps, interpret_page,
};
use hayro::kurbo::{Affine, BezPath, PathEl, Point, Rect};
use sealwax_core::{Error, Instant, Limits, Result};
use sealwax_text::{Clock, CodedImage, decoded_pixel, decoding_time, stop_interpreting};

mod dashes;

/// A pixel of an image or a pattern.
const PIXEL: f64 = 4.0;
/// A pixel of a shading while it is sampled.
const SAMPLE: f64 = 16.0;
/// Anything drawn, whatever its size.
const DRAWN: f64 = 64.0;
/// A pixel along an outline.
const OUTLINE: f64 = 24.0;
/// The copies of a pattern's cell read; more are counted as these.
const COPIES_READ: f64 = 4.0;
/// The nanoseconds one thing takes to be drawn.
const DRAWING: f64 = 500.0;
/// How far from a gradient the renderer may draw it without sampling it, as it asks.
const GRADIENT_TOLERANCE: f32 = 0.01;

/// Check that drawing `page`, mapped by `transform`, to an image of `width` x `height` pixels
/// takes no more than `limits` allow.
///
/// # Errors
/// [`Error::LimitExceeded`] naming `max_render_bytes`, `max_page_cost` for patterns repeated too
/// many times, or the bound an image passes once its own data are read.
pub(crate) fn check<'a>(
    page: &'a Page<'a>,
    cache: &InterpreterCache<'a>,
    transform: Affine,
    (width, height): (u16, u16),
    limits: &Limits,
) -> Result<()> {
    let mut meter = Meter::new(f64::from(width), f64::from(height), limits);
    let mut context = Context::new(
        transform,
        meter.target,
        cache,
        page.xref(),
        InterpreterSettings::default(),
    );
    let start = Instant::now();
    // The meter leaves the interpreter when a bound is passed or the time is up.
    let read = catch_unwind(AssertUnwindSafe(|| {
        interpret_page(page, &mut context, &mut meter);
    }));
    limits.check_time()?;
    match (meter.passed(), read) {
        (Some(Refusal::Limit(what)), _) => Err(Error::LimitExceeded { what }),
        (Some(Refusal::Unsupported(what)), _) => Err(Error::Unsupported { what }),
        (None, Err(panic)) => resume_unwind(panic),
        // The renderer interprets the page as long again, decodes its images, and cannot be
        // stopped.
        (None, Ok(())) => {
            let decoding = Duration::try_from_secs_f64(meter.decoding / 1e9);
            limits.check_time_for(start.elapsed() + decoding.unwrap_or(Duration::MAX / 2))
        }
    }
}

/// Why a page is not drawn.
#[derive(Clone, Copy)]
enum Refusal {
    /// The bound passed.
    Limit(&'static str),
    /// What the renderer cannot draw.
    Unsupported(&'static str),
}

/// Adds up what the renderer holds to draw one image: a page, the cell of a pattern or a mask.
struct Meter {
    /// The image, in pixels.
    target: Rect,
    /// Bytes kept until the image is done.
    kept: f64,
    /// The most bytes held at once.
    peak: f64,
    /// What is drawn, the copies of a pattern's cell each counted.
    drawn: f64,
    /// The least time decoding the images takes, in nanoseconds.
    decoding: f64,
    /// The soft masks drawn: the renderer keeps each once.
    masks: HashSet<u128>,
    /// What the data of the images say of them, read once for all the images drawn apart.
    coded: Rc<RefCell<HashMap<ObjectIdentifier, Option<CodedImage>>>>,
    /// The bound an image passes by itself, or what cannot be drawn.
    refused: Option<Refusal>,
    limits: Limits,
    clock: Rc<Clock>,
    /// Whether the image is the page: what passes a bound apart is told to the page first.
    is_page: bool,
}

impl Meter {
    fn new(width: f64, height: f64, limits: &Limits) -> Self {
        Self {
            target: Rect::new(0.0, 0.0, width, height),
            kept: 0.0,
            peak: 0.0,
            drawn: 0.0,
            decoding: 0.0,
            masks: HashSet::new(),
            coded: Rc::default(),
            refused: None,
            limits: *limits,
            clock: Rc::new(Clock::new(limits)),
            is_page: true,
        }
    }

    /// A meter for an image drawn apart, of `width` x `height` pixels.
    fn apart(&self, width: f64, height: f64) -> Self {
        Self {
            coded: Rc::clone(&self.coded),
            clock: Rc::clone(&self.clock),
            is_page: false,
            ..Self::new(width, height, &self.limits)
        }
    }

    /// The bound passed, if one is: nothing more is counted then.
    #[allow(clippy::cast_precision_loss)]
    fn passed(&self) -> Option<Refusal> {
        if self.refused.is_some() {
            self.refused
        } else if self.peak > self.limits.max_render_bytes as f64 {
            Some(Refusal::Limit("max_render_bytes"))
        } else if self.drawn > self.limits.max_page_cost as f64 || self.reads_too_much() {
            Some(Refusal::Limit("max_page_cost"))
        } else {
            None
        }
    }

    /// Whether the images drawn apart, each in another, were read too many times already.
    fn reads_too_much(&self) -> bool {
        self.clock.looks() > self.limits.max_page_cost
    }

    /// Whether nothing more is to be read. Leaves the interpreter then, if it can be left.
    fn is_done(&self) -> bool {
        self.clock.look();
        let done = self.passed().is_some();
        if done && (self.is_page || self.reads_too_much()) {
            stop_interpreting();
        }
        done
    }

    fn keep(&mut self, bytes: f64) {
        self.kept += number(bytes);
        self.hold(0.0);
    }

    /// Hold `bytes` a moment, with what is kept.
    fn hold(&mut self, bytes: f64) {
        self.peak = self.peak.max(self.kept + number(bytes));
    }

    /// An outline `length` pixels long.
    fn outline(&mut self, length: f64) {
        self.drawn += 1.0;
        self.keep(DRAWN + OUTLINE * length);
    }

    fn mask(&mut self, mask: Option<&SoftMask<'_>>) {
        let Some(mask) = mask else { return };
        if !self.masks.insert(mask.cache_key()) {
            return;
        }
        let mut drawn = self.apart(self.target.width(), self.target.height());
        mask.interpret(&mut drawn);
        self.refused = self.refused.or(drawn.refused);
        self.drawn += drawn.drawn;
        self.decoding += drawn.decoding;
        self.hold(self.target.area() * PIXEL + drawn.peak);
        self.keep(self.target.area());
    }

    /// `paint` over `area`, in pixels.
    fn paint(&mut self, paint: &Paint<'_>, area: Rect) {
        let Paint::Pattern(pattern) = paint else {
            return;
        };
        let area = area.intersect(self.target);
        match &**pattern {
            Pattern::Shading(shading) => {
                if sampled(shading) {
                    let (width, height) = texture_dimensions(area.expand(), 1.0);
                    let pixels = f64::from(width) * f64::from(height);
                    self.hold(pixels * (SAMPLE + PIXEL));
                    self.keep(pixels * PIXEL);
                }
            }
            Pattern::Tiling(tiling) => self.tiles(tiling, area),
        }
    }

    /// The renderer draws the cell of a pattern to an image, which it repeats; an area smaller
    /// than the cell has an image of its own size.
    fn tiles(&mut self, tiling: &TilingPattern<'_>, area: Rect) {
        let area = tiling.matrix.inverse().transform_rect_bbox(area);
        let (x_advance, y_advance) = x_y_advances(&tiling.matrix);
        let (cell, across, down) = (tiling.bbox, x_advance.length(), y_advance.length());
        let x = Tiles::new(
            across,
            (cell.x0, cell.x1),
            tiling.x_step,
            (area.x0, area.x1),
        );
        let y = Tiles::new(down, (cell.y0, cell.y1), tiling.y_step, (area.y0, area.y1));
        let copies = x.copies * y.copies;
        let mut drawn = self.apart(x.size, y.size);
        let to_image =
            Affine::scale_non_uniform(x.scale, y.scale) * Affine::translate((-x.start, -y.start));
        let mut read = 0.0;
        'copies: for down in y.offsets() {
            for across in x.offsets() {
                if read >= COPIES_READ || drawn.passed().is_some() {
                    break 'copies;
                }
                read += 1.0;
                let offset = Affine::translate((across, down));
                tiling.interpret(&mut drawn, to_image * offset);
            }
        }
        let times = (copies / COPIES_READ).max(1.0);
        let image = x.size * y.size * PIXEL;
        self.refused = self.refused.or(drawn.refused);
        // A copy takes its clip even when it draws nothing.
        self.drawn += copies + drawn.drawn * times;
        self.decoding += drawn.decoding * times;
        self.hold(image + drawn.peak + drawn.kept * (times - 1.0));
        self.keep(image);
    }

    /// What the data of `image` say of it, when it is decoded as they say.
    fn coded(&mut self, image: &Stream<'_>) -> Option<CodedImage> {
        // An image in the content has no number to know it by.
        let id = image.dict().obj_id();
        if let Some(coded) = id.and_then(|id| self.coded.borrow().get(&id).copied()) {
            return coded;
        }
        let coded = match CodedImage::read(image, &self.limits) {
            Ok(coded) => coded,
            Err(error) => {
                self.refused = Some(Refusal::Limit(match error {
                    Error::LimitExceeded { what } => what,
                    _ => "max_image_pixels",
                }));
                return None;
            }
        };
        if let Some(id) = id {
            self.coded.borrow_mut().insert(id, coded);
        }
        coded
    }

    /// The pixels of `image`, decoded then brought to the size they show, `shown`; an image's
    /// alpha of the same size as its colours is not kept apart.
    fn image(&mut self, image: &Stream<'_>, size: (u32, u32), shown: (f64, f64), apart: bool) {
        let coded = self.coded(image);
        let size = coded.map_or(size, |coded| (coded.width, coded.height));
        // A JPEG 2000 image is decoded halved as many times as it stays larger than shown, when
        // its data allow.
        let halvings = coded.map_or(0.0, |coded| f64::from(coded.halvings));
        let larger = (f64::from(size.0) / shown.0).min(f64::from(size.1) / shown.1);
        let factor = larger.max(1.0).log2().floor().min(halvings).exp2();
        let (width, height) = (f64::from(size.0) / factor, f64::from(size.1) / factor);
        let kept = if shown.0 < width || shown.1 < height {
            shown.0 * shown.1
        } else {
            width * height
        };
        self.hold(width * height * decoded_pixel(image, coded) + kept * PIXEL);
        self.decode(image, coded, width * height);
        if apart {
            self.keep(kept * PIXEL);
        }
    }

    /// The renderer decodes an image each time it is drawn, here to `pixels`.
    fn decode(&mut self, image: &Stream<'_>, coded: Option<CodedImage>, pixels: f64) {
        #[allow(clippy::cast_precision_loss)]
        let bytes = image.raw_data().len() as f64;
        let time = number(decoding_time(image, coded, pixels, bytes));
        self.decoding += time;
        self.drawn += time / DRAWING;
    }

    /// A stencil painted with a pattern: the renderer makes a mask of the whole image of it. Its
    /// paint is told only once it is decoded, which what it holds allows here.
    fn stencil(&mut self, stencil: &StencilImage<'_, '_>, area: Rect) {
        if self.passed().is_some() {
            return;
        }
        stencil.with_stencil(
            |_, paint| {
                if matches!(paint, Paint::Pattern(_)) {
                    self.hold(self.target.area() * PIXEL);
                    self.keep(self.target.area());
                    self.paint(paint, area);
                }
            },
            Some((1, 1)),
        );
    }
}

impl<'a> Device<'a> for Meter {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, draw_mode: &DrawMode) {
        if self.is_done() {
            return;
        }
        self.mask(props.soft_mask.as_ref());
        let length = length(path, props.transform, self.target);
        let area = props.transform.transform_rect_bbox(path.control_box());
        for line in lines(draw_mode) {
            self.outline(length);
            if let Some(line) = line {
                self.dashed(path, props.transform, line);
            }
            let reach = line.map_or(0.0, |line| line_width(props.transform, line.line_width));
            self.paint(&props.paint, area.inflate(reach, reach));
        }
    }

    fn push_clip_path(&mut self, clip_path: &ClipPath) {
        if !self.is_done() {
            let length = length(&clip_path.path, Affine::IDENTITY, self.target);
            self.outline(length);
        }
    }

    fn push_transparency_group(
        &mut self,
        _opacity: f32,
        mask: Option<SoftMask<'a>>,
        _blend_mode: BlendMode,
        _isolated: bool,
        _knockout: bool,
    ) {
        if !self.is_done() {
            self.outline(0.0);
            self.mask(mask.as_ref());
        }
    }

    fn draw_glyph_run(
        &mut self,
        glyph_run: &GlyphRun<'_, 'a>,
        props: DrawProps<'a>,
        draw_mode: &DrawMode,
    ) {
        if self.is_done() {
            return;
        }
        self.mask(props.soft_mask.as_ref());
        for line in lines(draw_mode) {
            let mut area: Option<Rect> = None;
            for glyph in glyph_run.glyphs() {
                match &**glyph {
                    Glyph::Outline(outline) => {
                        if let Some(line) = line {
                            let outline = glyph.transform() * outline.outline();
                            self.dashed(&outline, props.transform, line);
                        }
                        // A glyph within its em square, in thousandths, and what reaches below.
                        let em = (props.transform * glyph.transform())
                            .transform_rect_bbox(Rect::new(0.0, -250.0, 1000.0, 1000.0));
                        let shown = em.intersect(self.target);
                        self.outline(1.5 * (shown.width() + shown.height()));
                        area = Some(area.map_or(em, |area| area.union(em)));
                    }
                    Glyph::Type3(drawn) => {
                        drawn.interpret(self, props.transform, glyph.transform(), &props.paint);
                    }
                }
            }
            if let Some(area) = area {
                self.paint(&props.paint, area);
            }
        }
    }

    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        let size = (image.width(), image.height());
        let area = props.transform.transform_rect_bbox(Rect::new(
            0.0,
            0.0,
            f64::from(size.0),
            f64::from(size.1),
        ));
        // The renderer decodes no image off the page.
        if self.is_done() || !area.overlaps(self.target) {
            return;
        }
        self.outline(0.0);
        self.mask(props.soft_mask.as_ref());
        let (x_advance, y_advance) = x_y_advances(&props.transform);
        let shown = (
            (x_advance.length() * f64::from(size.0)).ceil().max(1.0),
            (y_advance.length() * f64::from(size.1)).ceil().max(1.0),
        );
        match &image {
            Image::Raster(raster) => {
                let stream = raster.stream();
                self.image(stream, size, shown, true);
                for key in [&b"SMask"[..], b"Mask"] {
                    if let Some(alpha) = stream.dict().get::<Stream<'_>>(key) {
                        let dict = alpha.dict();
                        let side = |short: &[u8], long: &[u8]| {
                            let side = dict.get::<u32>(short).or_else(|| dict.get::<u32>(long));
                            side.unwrap_or(0)
                        };
                        let alpha_size = (side(b"W", b"Width"), side(b"H", b"Height"));
                        self.image(&alpha, alpha_size, shown, alpha_size != size);
                    }
                }
            }
            Image::Stencil(stencil) => {
                self.image(stencil.stream(), size, shown, true);
                self.stencil(stencil, area);
            }
        }
    }

    fn pop_clip(&mut self) {}

    fn pop_transparency_group(&mut self) {}
}

/// Whether the renderer draws `shading` from samples, one a pixel, and not as a gradient.
fn sampled(shading: &ShadingPattern) -> bool {
    if !matches!(
        *shading.shading.shading_type,
        ShadingType::RadialAxial { .. }
    ) {
        return true;
    }
    let encoded = shading.encode();
    match &encoded.shading_type {
        EncodedShadingType::RadialAxial(gradient) => gradient
            .as_svg_gradient(&encoded, GRADIENT_TOLERANCE)
            .is_none(),
        _ => true,
    }
}

/// `value`, or 0 when it is not a number, as the renderer takes it: one left in a sum would pass
/// no bound, whatever is added.
fn number(value: f64) -> f64 {
    if value.is_nan() { 0.0 } else { value }
}

/// The ways `mode` draws a shape: filled (`None`), then along its outline.
fn lines(mode: &DrawMode) -> impl Iterator<Item = Option<&StrokeProps>> {
    let (filled, line) = match mode {
        DrawMode::Fill(_) => (true, None),
        DrawMode::Stroke(line) => (false, Some(line)),
        DrawMode::FillAndStroke(_, line) => (true, Some(line)),
        DrawMode::Invisible => (false, None),
    };
    filled.then_some(None).into_iter().chain(line.map(Some))
}

/// The width of a line in pixels, one at least.
fn line_width(transform: Affine, width: f32) -> f64 {
    let (x, y) = x_y_advances(&transform);
    (x.length().max(y.length()) * f64::from(width)).max(1.0)
}

/// How long `path` is on `target`, across and down: a point off it counts at its edge, a curve
/// along its control points.
fn length(path: &BezPath, transform: Affine, target: Rect) -> f64 {
    let on_target = |point: Point| {
        let point = transform * point;
        Point::new(
            point.x.clamp(target.x0, target.x1),
            point.y.clamp(target.y0, target.y1),
        )
    };
    let (mut start, mut at, mut length) = (Point::ZERO, Point::ZERO, 0.0);
    let mut to = |from: &mut Point, point: Point| {
        length += (point.x - from.x).abs() + (point.y - from.y).abs();
        *from = point;
    };
    for element in path.elements() {
        match *element {
            PathEl::MoveTo(p) => {
                start = on_target(p);
                at = start;
            }
            PathEl::LineTo(p) => to(&mut at, on_target(p)),
            PathEl::QuadTo(a, p) => [a, p].into_iter().for_each(|p| to(&mut at, on_target(p))),
            PathEl::CurveTo(a, b, p) => {
                [a, b, p]
                    .into_iter()
                    .for_each(|p| to(&mut at, on_target(p)));
            }
            PathEl::ClosePath => to(&mut at, start),
        }
    }
    length
}

/// One axis of the image the renderer makes of a pattern's cell.
struct Tiles {
    /// Where the image starts, in the pattern's space.
    start: f64,
    /// Pixels per unit of the pattern's space.
    scale: f64,
    /// In pixels.
    size: f64,
    step: f64,
    /// The copies of the cell drawn in the image, from this one on.
    first: f64,
    copies: f64,
}

impl Tiles {
    /// As the renderer sizes it, for a cell repeated every `step` over `area`.
    fn new(scale: f64, cell: (f64, f64), step: f32, area: (f64, f64)) -> Self {
        let step = f64::from(step.abs());
        let scale = (step * scale).round().max(1.0) / step;
        let (start, size, first, last) = if (area.1 - area.0).max(0.0) >= step {
            let first = ((cell.0 - cell.1) / step).floor() + 1.0;
            (cell.0, (step * scale).round(), first, 0.0)
        } else {
            let start = cell.0 + ((area.0 - cell.0) * scale).floor() / scale;
            let size = ((area.1 - start) * scale).ceil().max(1.0);
            let first = ((area.0 - cell.1) / step).ceil();
            (start, size, first, ((area.1 - cell.0) / step).floor())
        };
        // The renderer counts the copies in 32 bits.
        let copy = |copy: f64| number(copy).clamp(f64::from(i32::MIN), f64::from(i32::MAX));
        let (first, last) = (copy(first), copy(last));
        Self {
            start,
            scale,
            size: number(size).clamp(0.0, f64::from(u16::MAX)),
            step,
            first,
            copies: (last - first + 1.0).max(0.0),
        }
    }

    /// Where the first copies are, as many as are read.
    fn offsets(&self) -> impl Iterator<Item = f64> {
        let copies = [0.0, 1.0, 2.0, 3.0].into_iter();
        copies
            .take_while(|copy| *copy < self.copies)
            .map(|copy| (self.first + copy) * self.step)
    }
}
