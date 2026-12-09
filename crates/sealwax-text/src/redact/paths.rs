//! The paths painted: those under the areas are taken out, or keep clipping.

use std::ops::Range;

use hayro_interpret::hayro_syntax::object::{Array, Name, Object};
use hayro_interpret::hayro_syntax::page::Resources;
use hayro_interpret::kurbo::Rect as KurboRect;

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
    pub(super) clips: bool,
}

impl<'a> Walker<'a, '_> {
    /// Operator `op` paints `path`, or ends it.
    pub(super) fn paint(
        &mut self,
        source: Source,
        op: &Op,
        operator: &[u8],
        path: Built,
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
        if let Some(mut outline) = path.outline {
            if matches!(operator, b"s" | b"b" | b"b*") {
                outline.close();
            }
            let areas = self.areas.iter().copied();
            // In a soft mask, what fills a whole area says nothing of what is there, and all that is
            // painted through the mask would go with it.
            let areas: Vec<KurboRect> = if state.in_mask && !stroked && !tiled {
                areas
                    .filter(|area| !outline.is_even_over(*area, state.ctm))
                    .collect()
            } else {
                areas.collect()
            };
            let painted = outline.painted(stroked.then_some(&state.pen), state.ctm);
            if self.takes(&painted, &areas, tiled) {
                self.cut_path(source, op, path.ops, path.clips);
            }
        }
        self.used_patterns(used, self.taken != before);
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
