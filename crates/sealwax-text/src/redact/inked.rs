//! What a Type 3 glyph covers. Its procedure draws as a page does, and neither the box the font
//! gives nor the one the procedure announces has to hold it.

use std::collections::HashSet;
use std::panic::{AssertUnwindSafe, catch_unwind};

use hayro_font::Type3Glyph;
use hayro_interpret::font::{Glyph, GlyphRun};
use hayro_interpret::hayro_syntax::content::TypedIter;
use hayro_interpret::hayro_syntax::object::{Dict, Stream};
use hayro_interpret::hayro_syntax::page::Resources;
use hayro_interpret::kurbo::{Affine, BezPath, Rect, Shape as _};
use hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterSettings, SoftMask, interpret,
};

use super::shown::UNITS;
use super::{Names, Source, Walker, resources_source};
use crate::outline::{Outline, Pen};
use crate::timed::Timed;

/// How many forms without resources of their own the procedure of a glyph is followed through.
const MAX_BORROWING: usize = 64;

/// How far from the origin drawing goes, each way.
const EVERYWHERE: f64 = 1e9;

/// A glyph, with the content around it when it draws with the resources of that, and the pen it
/// draws with.
pub(super) type InkKey = (u128, Option<Source>, String);

impl<'a> Walker<'a, '_> {
    /// The box of what `glyph` draws with `pen`, in glyph units; `None` when it draws nothing. What
    /// has no bounds, as a shading, is within `font_box` when the font has one.
    pub(super) fn ink_of(
        &mut self,
        source: Source,
        glyph: &Type3Glyph<'a>,
        around: &Resources<'a>,
        font_box: Option<[f64; 4]>,
        pen: &Pen,
    ) -> Option<Rect> {
        let own = glyph
            .program()?
            .dict()
            .get::<Dict<'a>>(b"Resources")
            .or_else(|| glyph.font().resources())
            .map(Resources::new);
        let scope = own.is_none().then(|| resources_source(&self.plan, source));
        let key = (glyph.cache_key(), scope, pen.operators());
        if let Some(known) = self.inks.get(&key) {
            return *known;
        }
        let bounds = font_box
            .map(|[x0, y0, x1, y1]| Rect::new(x0, y0, x1, y1).abs())
            .filter(|bounds| bounds.area() > 0.0);
        if let (Some(scope), Ok(procedure)) = (scope, glyph.program()?.decoded_data()) {
            self.borrow(scope, &procedure, around);
        }
        let found = self.drawn_by(glyph, own.as_ref().unwrap_or(around), bounds, &key.2);
        self.inks.insert(key, found);
        found
    }

    /// Note what `content`, drawn with `resources` of `scope`, names there, and what the forms it
    /// draws that have no resources of their own do.
    fn borrow(&mut self, scope: Source, content: &[u8], resources: &Resources<'a>) {
        let mut contents = vec![content.to_vec()];
        let mut seen = HashSet::new();
        while let Some(content) = contents.pop() {
            let names = Names::of(&content);
            for name in names.objects() {
                let form = resources.x_objects.get::<Stream<'a>>(name.as_slice());
                let Some(form) = form.filter(|form| !form.dict().contains_key(b"Resources")) else {
                    continue;
                };
                if seen.insert(form.raw_data().as_ptr()) && seen.len() <= MAX_BORROWING {
                    contents.extend(form.decoded_data().ok().map(|data| data.to_vec()));
                }
            }
            self.plan.borrowed.entry(scope).or_default().extend(&names);
        }
    }

    fn drawn_by(
        &self,
        glyph: &Type3Glyph<'a>,
        resources: &Resources<'a>,
        bounds: Option<Rect>,
        pen: &str,
    ) -> Option<Rect> {
        let mut content = pen.as_bytes().to_vec();
        content.extend_from_slice(&glyph.program()?.decoded_data().ok()?);
        let matrix = glyph.font().matrix();
        let place = Affine::scale(UNITS) * matrix;
        let everywhere = Rect::new(-EVERYWHERE, -EVERYWHERE, EVERYWHERE, EVERYWHERE);
        let mut context = Context::new(
            place,
            everywhere,
            &self.cache,
            self.pdf.xref(),
            InterpreterSettings::default(),
        );
        let mut inked = Inked {
            bounds: bounds.map(|bounds| place.transform_rect_bbox(bounds)),
            clips: vec![everywhere],
            found: None,
        };
        let interpreted = catch_unwind(AssertUnwindSafe(|| {
            interpret(
                TypedIter::new(&content),
                resources,
                &mut context,
                &mut Timed::new(&mut inked, &self.limits),
            );
        }));
        if interpreted.is_err() {
            return Some(everywhere);
        }
        // hayro moves the glyph by what the matrix of the font does in ems, others by as many
        // glyph units.
        let moved = matrix.translation() * (1.0 - UNITS);
        inked.found.map(|found| found.union(found + moved))
    }
}

/// A device that keeps the box of all that is drawn.
struct Inked {
    /// The box of what has none of its own.
    bounds: Option<Rect>,
    /// The box of each clip and of those around it.
    clips: Vec<Rect>,
    found: Option<Rect>,
}

impl Inked {
    fn add(&mut self, drawn: Rect) {
        let clip = self.clips.last().copied().unwrap_or(drawn);
        let mut drawn = drawn.intersect(clip);
        if let Some(bounds) = self
            .bounds
            .filter(|_| drawn.width().max(drawn.height()) > EVERYWHERE)
        {
            drawn = drawn.intersect(bounds);
        }
        if !drawn.is_finite() || drawn.width() < 0.0 || drawn.height() < 0.0 {
            return;
        }
        self.found = Some(self.found.map_or(drawn, |found| found.union(drawn)));
    }

    fn add_path(&mut self, path: &BezPath, transform: Affine, mode: &DrawMode) {
        let pen = match mode {
            DrawMode::Stroke(line) | DrawMode::FillAndStroke(_, line) => Some(Pen::of(line)),
            DrawMode::Fill(_) | DrawMode::Invisible => None,
        };
        for painted in Outline::of(path).painted(pen.as_ref(), transform) {
            self.add(painted);
        }
    }
}

impl<'a> Device<'a> for Inked {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, mode: &DrawMode) {
        self.add_path(path, props.transform, mode);
    }

    fn push_clip_path(&mut self, clip: &ClipPath) {
        let around = self.clips.last().copied();
        let clip = clip.path.bounding_box();
        self.clips
            .push(around.map_or(clip, |around| around.intersect(clip)));
    }

    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
        for glyph in run.glyphs() {
            match &**glyph {
                Glyph::Outline(outline) => {
                    let path = glyph.transform() * outline.outline();
                    self.add_path(&path, props.transform, mode);
                }
                Glyph::Type3(inner) => {
                    inner.interpret(self, props.transform, glyph.transform(), &props.paint);
                }
            }
        }
    }

    fn draw_image(&mut self, _: Image<'a, '_>, props: ImageDrawProps<'a>) {
        let square = Rect::new(0.0, 0.0, 1.0, 1.0);
        self.add(props.transform.transform_rect_bbox(square));
    }

    fn pop_clip(&mut self) {
        self.clips.pop();
    }

    fn pop_transparency_group(&mut self) {}
}
