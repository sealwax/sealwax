//! The text shown: where each glyph goes, those under the areas, and the operators written without
//! them.

use std::collections::BTreeSet;
use std::ops::Range;

use hayro_font::{CharCode, Font, OutlineGlyph};
use hayro_interpret::hayro_syntax::page::Resources;
use hayro_interpret::kurbo::{Affine, BezPath, Point, Rect as KurboRect, Shape as _, Vec2};

use super::clipped::outlined;
use super::{Source, State, Walker};
use crate::area::{corners, covered};
use crate::outline::Outline;
use crate::scan::{Op, Operand, object_end};

/// Glyph units per em (hayro-font's).
pub(super) const UNITS: f64 = 1000.0;
/// How far below its baseline a glyph's box goes, and above it, in ems.
const DESCENT: f64 = 0.2;
const ASCENT: f64 = 0.8;
/// The font size under which the adjustments of a `TJ`, which it multiplies, move by nothing.
const FLAT: f64 = 1e-4;

/// A code of a string shown.
#[derive(Debug, Clone)]
struct Code {
    bytes: Vec<u8>,
    /// The `TJ` adjustment that moves as far as the code does.
    adjustment: f64,
}

/// An element of what an operator shows.
#[derive(Debug, Clone)]
enum Element {
    Codes(Vec<Code>),
    Adjust(f64),
}

/// The operators that set the font at a size of 1, then as it was: what is too small for an
/// adjustment to move by anything is written between them.
#[derive(Debug, Clone)]
struct Resized {
    to_one: Vec<u8>,
    back: Vec<u8>,
}

/// A text-showing operator, and the codes of it to take out.
#[derive(Debug, Clone)]
pub(super) struct Shown {
    /// What is written before the `TJ` that replaces it: `T*` for `'`, the spacing and `T*` for
    /// `"`.
    prefix: Vec<u8>,
    elements: Vec<Element>,
    /// The codes taken out, numbered across the elements.
    pub(super) removed: BTreeSet<usize>,
    /// The codes whose outlines clip.
    pub(super) clipping: BTreeSet<usize>,
    /// Its font could not be read: the strings are taken out whole when any is.
    pub(super) unread: bool,
    resized: Option<Resized>,
}

/// A text-showing operator met.
pub(super) struct Showing<'c> {
    pub(super) content: &'c [u8],
    pub(super) index: usize,
    pub(super) op: &'c Op,
    pub(super) prefix: Vec<u8>,
}

/// What a `TJ` is written of.
enum Piece {
    Codes(Vec<u8>),
    Adjust(f64),
}

impl Shown {
    /// Whether none of its codes stays.
    pub(super) fn is_gone(&self) -> bool {
        let codes = self.elements.iter().map(|element| match element {
            Element::Codes(codes) => codes.len(),
            Element::Adjust(_) => 0,
        });
        self.removed.len() >= codes.sum()
    }

    /// The `TJ` that replaces it, the codes taken out turned into adjustments.
    pub(super) fn rewritten(&self) -> Vec<u8> {
        let mut out = self.prefix.clone();
        let Some(resized) = &self.resized else {
            write_array(&mut out, &self.pieces());
            return out;
        };
        write_array(&mut out, &[]);
        for piece in self.pieces() {
            out.push(b' ');
            if let Piece::Codes(_) = piece {
                write_array(&mut out, &[piece]);
                continue;
            }
            out.extend_from_slice(&resized.to_one);
            write_array(&mut out, &[piece]);
            out.push(b' ');
            out.extend_from_slice(&resized.back);
        }
        out
    }

    /// The codes that stay, and how far the others moved between them.
    fn pieces(&self) -> Vec<Piece> {
        let mut pieces = Vec::new();
        let adjust = |pieces: &mut Vec<Piece>, by: f64| match pieces.last_mut() {
            Some(Piece::Adjust(sum)) => *sum += by,
            _ => pieces.push(Piece::Adjust(by)),
        };
        let mut index = 0;
        for element in &self.elements {
            let codes = match element {
                Element::Adjust(by) => {
                    adjust(&mut pieces, *by);
                    continue;
                }
                Element::Codes(codes) => codes,
            };
            for code in codes {
                if self.removed.contains(&index) {
                    adjust(&mut pieces, code.adjustment);
                } else if let Some(Piece::Codes(run)) = pieces.last_mut() {
                    run.extend_from_slice(&code.bytes);
                } else {
                    pieces.push(Piece::Codes(code.bytes.clone()));
                }
                index += 1;
            }
        }
        pieces.retain(|piece| !matches!(piece, Piece::Adjust(0.0)));
        pieces
    }
}

fn write_array(out: &mut Vec<u8>, pieces: &[Piece]) {
    out.push(b'[');
    for piece in pieces {
        let text = match piece {
            Piece::Adjust(by) => number_text(*by),
            Piece::Codes(run) => {
                let digits: String = run.iter().map(|byte| format!("{byte:02X}")).collect();
                format!("<{digits}>")
            }
        };
        out.extend_from_slice(text.as_bytes());
        out.push(b' ');
    }
    out.extend_from_slice(b"] TJ");
}

/// A number as content streams write it, as precise as hayro reads it, in an `f32`: a large matrix
/// makes the smallest spacing count.
pub(super) fn number_text(value: f64) -> String {
    #[allow(clippy::cast_possible_truncation)]
    let read = value as f32;
    if read == 0.0 || !read.is_finite() {
        return "0".to_owned();
    }
    format!("{read}")
}

/// How the glyphs of one operator are placed.
struct Setting<'f, 'a> {
    /// None when no font can be read, hayro's fallback included.
    font: Option<&'f Font<'a>>,
    horizontal: bool,
    /// The horizontal scale, when it applies to the advance: hayro stretches vertical glyphs by
    /// it too, but moves past them as if it were 1.
    scale: f64,
    /// The text space of the glyphs, before the text matrix.
    temp: Affine,
    /// What the adjustments of the `TJ` written are multiplied by: the font size, or 1 when it is
    /// [`FLAT`].
    written_size: f64,
}

impl<'f, 'a> Setting<'f, 'a> {
    fn new(font: Option<&'f Font<'a>>, state: &State<'a>) -> Self {
        let horizontal = font.is_none_or(Font::is_horizontal);
        let size = state.size;
        Self {
            font,
            horizontal,
            scale: if horizontal { state.scale } else { 1.0 },
            temp: Affine::new([size * state.scale, 0.0, 0.0, size, 0.0, state.rise]),
            written_size: if size.abs() < FLAT { 1.0 } else { size },
        }
    }

    /// Move the text matrix by `moved` in the direction of writing.
    fn advance(&self, state: &mut State<'a>, moved: f64) {
        state.tm *= if self.horizontal {
            Affine::translate((moved * self.scale, 0.0))
        } else {
            Affine::translate((0.0, moved))
        };
    }

    fn code(&self, bytes: &[u8], at: usize) -> CharCode {
        self.font.map_or(
            CharCode {
                value: u32::from(bytes[at]),
                len: 1,
            },
            |font| font.read_code(bytes, at),
        )
    }
}

impl<'a> Walker<'a, '_> {
    /// Place the codes `shown` shows, from the text matrix of `state`, which moves past them, and
    /// note those under the areas.
    pub(super) fn show(
        &mut self,
        source: Source,
        showing: Showing<'_>,
        shown: &[Operand],
        resources: &Resources<'a>,
        state: &mut State<'a>,
    ) {
        let font = state.font.clone().or_else(|| self.fallback());
        let setting = Setting::new(font.as_ref(), state);
        let mut elements = Vec::new();
        let mut removed = BTreeSet::new();
        let mut clipping = BTreeSet::new();
        let mut first = 0;
        for item in shown {
            match item {
                Operand::Number(n) => {
                    setting.advance(state, -n / UNITS * state.size);
                    elements.push(Element::Adjust(n * state.size / setting.written_size));
                }
                Operand::String(bytes) => {
                    let mut codes = Vec::new();
                    let mut at = 0;
                    while at < bytes.len() {
                        let code = setting.code(bytes, at);
                        let length = usize::from(code.len).clamp(1, bytes.len() - at);
                        if self.is_under(source, &setting, code, resources, state) {
                            removed.insert(first + codes.len());
                        }
                        if state.clips_text && outlined(setting.font, code) {
                            clipping.insert(first + codes.len());
                        }
                        let moved = moved_by(&setting, code, length, state);
                        setting.advance(state, moved);
                        codes.push(Code {
                            bytes: bytes[at..at + length].to_vec(),
                            adjustment: -moved * UNITS / setting.written_size,
                        });
                        at += length;
                    }
                    first += codes.len();
                    elements.push(Element::Codes(codes));
                }
                _ => {}
            }
        }
        let unread = font.is_none();
        if unread && !removed.is_empty() {
            removed = (0..first).collect();
        }
        if !removed.is_empty() {
            self.lose();
        }
        let resized = resized(&showing, state);
        if state.size.abs() < FLAT && resized.is_none() {
            stay_put(&mut elements);
        }
        let shown = Shown {
            prefix: showing.prefix,
            elements,
            removed,
            clipping,
            unread,
            resized,
        };
        self.note(
            source,
            showing.index,
            showing.op.start..showing.op.end,
            shown,
        );
    }

    fn note(&mut self, source: Source, index: usize, range: Range<usize>, shown: Shown) {
        let ops = self.shown.entry(source).or_default();
        match ops.get_mut(&index) {
            // A form drawn again: what any drawing puts under an area is taken out.
            Some((_, existing)) => {
                existing.removed.extend(shown.removed);
                existing.clipping.extend(shown.clipping);
            }
            None => {
                ops.insert(index, (range, shown));
            }
        }
    }

    /// Whether what `code` shows is under an area.
    fn is_under(
        &mut self,
        source: Source,
        setting: &Setting<'_, 'a>,
        code: CharCode,
        resources: &Resources<'a>,
        state: &State<'a>,
    ) -> bool {
        let units = Affine::scale(1.0 / UNITS);
        let Some(font) = setting.font else {
            // Where each glyph lies is not known: the string's start decides.
            let origin = state.ctm * state.tm * setting.temp * Point::ZERO;
            return self.areas.iter().any(|area| area.contains(origin));
        };
        let displacement = font.origin_displacement(code);
        let in_user_space = state.tm * setting.temp * units * Affine::translate(displacement);
        let place = state.ctm * in_user_space;
        let outline = match font.glyph(font.map_code(code), code) {
            hayro_font::FontGlyph::Outline(glyph) => stretched(font, code, &glyph),
            hayro_font::FontGlyph::Type3(glyph) => {
                let ink = self.ink_of(source, &glyph, resources, state.font_box, &state.pen);
                return covered(
                    &corners(box_of(setting, font, code, ink)).map(|corner| place * corner),
                    self.areas,
                );
            }
        };
        let ink = outline.as_ref().map(|outline| outline.bounding_box());
        covered(
            &corners(box_of(setting, font, code, ink)).map(|corner| place * corner),
            self.areas,
        ) || outline
            .filter(|_| state.strokes_text)
            .is_some_and(|outline| self.line_is_under(&outline, in_user_space, state))
    }

    /// Whether the line drawn around a glyph is under an area.
    fn line_is_under(&self, outline: &BezPath, place: Affine, state: &State<'a>) -> bool {
        let ink = corners(outline.bounding_box()).map(|corner| state.ctm * place * corner);
        let reach = state.pen.reach(state.ctm);
        let around: Vec<KurboRect> = self
            .areas
            .iter()
            .map(|area| area.inflate(reach.x, reach.y))
            .collect();
        if covered(&ink, &around) {
            return true;
        }
        let outline = Outline::of(&(place * outline));
        outline.tips(&state.pen).any(|(corner, tip)| {
            let (corner, tip) = (state.ctm * corner, state.ctm * tip);
            covered(&[corner, corner, tip, tip], self.areas)
        })
    }
}

/// How far `code`, of `length` bytes, moves the text, before the horizontal scale.
fn moved_by(setting: &Setting<'_, '_>, code: CharCode, length: usize, state: &State<'_>) -> f64 {
    let advance = setting
        .font
        .map_or(Vec2::ZERO, |font| font.code_advance(code));
    let along = if setting.horizontal {
        advance.x
    } else {
        advance.y
    };
    let word = if code.value == 32 && length == 1 {
        state.word_space
    } else {
        0.0
    };
    along / UNITS * state.size + state.char_space + word
}

/// The outline of `glyph`, as wide as hayro draws it: one of a font that is not embedded is made as
/// wide as the font says. None when it draws nothing.
fn stretched(font: &Font<'_>, code: CharCode, glyph: &OutlineGlyph) -> Option<BezPath> {
    let stretch = font.glyph_stretch(font.map_code(code), code);
    let outline = Affine::scale_non_uniform(stretch, 1.0) * glyph.outline();
    Some(outline).filter(|outline| outline.elements().len() > 1)
}

/// The box of a glyph, in glyph units: its advance, from below its baseline to above it, and its
/// `ink` wherever that goes (a mark of no advance drawn over the letter before it).
fn box_of(
    setting: &Setting<'_, '_>,
    font: &Font<'_>,
    code: CharCode,
    ink: Option<KurboRect>,
) -> KurboRect {
    let advance = font.code_advance(code);
    let displacement = font.origin_displacement(code);
    // Written vertically, the glyph hangs below its origin, centred on it: before its displacement
    // (-w/2, -vy), from 0 to w across and from vy less its advance down to vy.
    let mut glyph = if setting.horizontal {
        KurboRect::new(0.0, -DESCENT * UNITS, advance.x, ASCENT * UNITS)
    } else {
        KurboRect::new(
            0.0,
            -displacement.y + advance.y,
            -2.0 * displacement.x,
            -displacement.y,
        )
    }
    .abs();
    if let Some(ink) = ink {
        glyph = glyph.union(ink);
    }
    // A glyph of no width still means text: a twentieth of an em around its origin, so that an
    // area over it takes it.
    if glyph.width() < 1.0 {
        glyph = glyph.inflate(UNITS / 20.0, 0.0);
    }
    glyph
}

/// What sets the font of `showing` at a size of 1 and back, when its size asks for it and this
/// content set it.
fn resized(showing: &Showing<'_>, state: &State<'_>) -> Option<Resized> {
    let set = state.font_set.clone().filter(|_| state.size.abs() < FLAT)?;
    let name = set.start..object_end(showing.content, set.start);
    let mut to_one = showing.content[name].to_vec();
    to_one.extend_from_slice(b" 1 Tf ");
    let back = showing.content[set].to_vec();
    Some(Resized { to_one, back })
}

/// Take the adjustments off `elements`: the size they are for cannot be set.
fn stay_put(elements: &mut [Element]) {
    for element in elements {
        match element {
            Element::Adjust(by) => *by = 0.0,
            Element::Codes(codes) => codes.iter_mut().for_each(|code| code.adjustment = 0.0),
        }
    }
}
