//! The paths painted: those under the areas are taken out, or keep clipping.

use std::ops::Range;

use hayro_interpret::hayro_syntax::object::{Array, Name, Object};
use hayro_interpret::hayro_syntax::page::Resources;
use hayro_interpret::kurbo::{Affine, Point, Rect as KurboRect};

use super::{PathRedaction, PatternColour, Source, State, Walker};
use crate::area::meets;
use crate::outline::Outline;
use crate::scan::Op;

/// The path being built.
#[derive(Default)]
pub(super) struct Built {
    /// Its operators: another may come between them, a text object drawn in the middle of a path.
    pub(super) ops: Vec<Range<usize>>,
    /// What it covers; `None` before it has a point.
    pub(super) outline: Option<Outline>,
    /// Its `W` or `W*`, when it clips.
    pub(super) clip: Option<Range<usize>>,
}

impl<'a> Walker<'a, '_> {
    /// Operator `op` of `content` paints `path`, or ends it.
    pub(super) fn paint(
        &mut self,
        source: Source,
        (content, op): (&[u8], &Op),
        operator: &[u8],
        mut path: Built,
        state: &State<'a>,
    ) {
        if operator == b"n" {
            return;
        }
        let stroked = matches!(operator, b"S" | b"s" | b"B" | b"B*" | b"b" | b"b*");
        let filled = !matches!(operator, b"S" | b"s");
        let used: Vec<PatternColour> = [
            state.fill_pattern.clone().filter(|_| filled),
            state.stroke_pattern.clone().filter(|_| stroked),
        ]
        .into_iter()
        .flatten()
        .collect();
        let before = self.taken;
        // A tiling pattern draws content, images and text: a shape it paints goes under an area
        // whatever `paths` asks, so that none of it shows there.
        let tiled = used.iter().any(|colour| colour.tiled);
        if let Some(mut outline) = path.outline.take() {
            if matches!(operator, b"s" | b"b" | b"b*") {
                outline.close();
            }
            let painted = outline.painted(stroked.then_some(&state.pen), state.ctm);
            if self.takes(&painted, self.areas, tiled) {
                if state.in_mask {
                    self.exclude_areas(source, (content, op), path, state.ctm);
                    // It still paints, with its patterns.
                    return self.used_patterns(used, false);
                }
                self.cut_path(source, op, path.ops, path.clip.is_some());
            }
        }
        self.used_patterns(used, self.taken != before);
    }

    /// In a soft mask, a path under an area is kept, but painted through a clip that leaves the
    /// areas out: all that is painted through the mask would go with it, wherever it is, and its
    /// shape would show through what stays under the areas, a shading or blanked pixels.
    fn exclude_areas(
        &mut self,
        source: Source,
        (content, op): (&[u8], &Op),
        path: Built,
        ctm: Affine,
    ) {
        let Some(clip) = clip_out(self.areas, ctm) else {
            // It paints nothing.
            return self.cut_path(source, op, path.ops, path.clip.is_some());
        };
        let built: Vec<u8> = path
            .ops
            .iter()
            .flat_map(|range| content[range.clone()].iter().copied().chain(*b" "))
            .collect();
        let mut written = b"q ".to_vec();
        written.extend_from_slice(clip.as_bytes());
        written.extend_from_slice(&built);
        written.extend_from_slice(&content[op.start..op.end]);
        written.extend_from_slice(b" Q");
        let cuts = self.plan.cuts.entry(source).or_default();
        // A path that clips does so again, outside the clip that leaves the areas out.
        if let Some(clip) = path.clip {
            written.push(b' ');
            written.extend_from_slice(&built);
            written.extend_from_slice(&content[clip.clone()]);
            written.extend_from_slice(b" n");
            cuts.push((clip, Vec::new()));
        }
        cuts.extend(path.ops.into_iter().map(|range| (range, Vec::new())));
        cuts.push((op.start..op.end, written));
        self.plan.paths += 1;
        self.lose();
    }

    /// Whether a path that may be painted in each of the boxes `painted` goes, for `areas`.
    fn takes(&self, painted: &[KurboRect], areas: &[KurboRect], tiled: bool) -> bool {
        painted.iter().any(|painted| {
            areas.iter().any(|area| {
                if tiled {
                    return meets(*painted, *area);
                }
                match self.options.paths {
                    PathRedaction::Keep => false,
                    PathRedaction::Covered => area.contains_rect(*painted),
                    PathRedaction::Touched => meets(*painted, *area),
                }
            })
        })
    }

    /// A clipping path keeps clipping, painting nothing; any other goes, operator by operator.
    fn cut_path(&mut self, source: Source, op: &Op, built: Vec<Range<usize>>, clips: bool) {
        let cuts = self.plan.cuts.entry(source).or_default();
        if clips {
            cuts.push((op.start..op.end, b"n".to_vec()));
        } else {
            cuts.extend(built.into_iter().map(|range| (range, Vec::new())));
            cuts.push((op.start..op.end, Vec::new()));
        }
        self.plan.paths += 1;
        self.lose();
    }
}

/// The clip that leaves `areas` out, while `ctm` is set: one for each, everything but the area.
/// None when nothing drawn with `ctm` shows.
fn clip_out(areas: &[KurboRect], ctm: Affine) -> Option<String> {
    let back = ctm.inverse();
    if ctm.determinant().abs() < 1e-12 || !back.is_finite() {
        return None;
    }
    let everything = KurboRect::new(-1e7, -1e7, 1e7, 1e7);
    let mut clip = String::new();
    for area in areas {
        for rect in [everything, *area] {
            let around = [
                (rect.x0, rect.y0),
                (rect.x1, rect.y0),
                (rect.x1, rect.y1),
                (rect.x0, rect.y1),
            ];
            let [first, others @ ..] = around.map(|corner| back * Point::from(corner));
            clip += &format!("{} {} m ", number(first.x), number(first.y));
            for corner in others {
                clip += &format!("{} {} l ", number(corner.x), number(corner.y));
            }
            clip += "h ";
        }
        clip += "W* n ";
    }
    Some(clip)
}

/// `value` written in full: a clip falls where it should whatever the matrix.
fn number(value: f64) -> String {
    // Never with an exponent, which a content cannot hold.
    format!("{value}")
}

/// Whether colour space `name` is one of patterns: setting it leaves hayro with the pattern set.
pub(super) fn is_of_patterns(name: &[u8], resources: &Resources<'_>) -> bool {
    if name == b"Pattern" {
        return true;
    }
    let family = match resources.color_spaces.get::<Object<'_>>(name) {
        Some(Object::Name(family)) => Some(family),
        Some(Object::Array(space)) => first_name(&space),
        _ => None,
    };
    family.is_some_and(|family| family.as_ref() == b"Pattern")
}

fn first_name<'o>(space: &Array<'o>) -> Option<Name<'o>> {
    space.iter::<Object<'o>>().next()?.into_name()
}
