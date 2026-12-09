//! Text redacted: the glyphs drawn under areas of a page taken out of its content, as text that
//! no reader can extract any longer, rather than covered.
//!
//! The page's content, and the content of every form XObject it draws, is read operator by
//! operator, its text state followed as hayro follows it (ISO 32000-1, 9.4): each string is split
//! into codes and each code placed with the font's own reading and advance (hayro-font), the
//! glyph boxed from its advance and from 0.2 em below its baseline to 0.8 em above it, with all its
//! outline, the line drawn around it, or what its procedure draws (Type 3). A glyph whose box
//! overlaps an area by any surface is taken out. Its operator is written again as a `TJ` whose kept
//! codes are where they were: each run of codes taken out becomes the adjustment that moves as far
//! as they did, so that nothing after them moves.
//!
//! Text in a hidden optional content group is read like any other: hidden is not gone. So is the
//! group of a soft mask, where a graphics state sets it: what it shows, all that is painted through
//! it shows. A form XObject that loses text is written anew for this page, the page's resources
//! pointing to the copy, so that the other pages drawing the form keep it whole; what the page no
//! longer draws (the form, an image written anew or taken out) leaves its resources.
//!
//! What stands for content taken out goes with it: the `/ActualText`, `/Alt` and `/E` of the
//! marked-content sequences it was in (readers read them in its place), and of the structure
//! elements those are tied to, with their ancestors.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::ops::Range;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use hayro_font::{Font, FontCache};
use std::panic::{AssertUnwindSafe, catch_unwind};

use hayro_interpret::font::GlyphRun;
use hayro_interpret::hayro_syntax::Pdf;
use hayro_interpret::hayro_syntax::content::TypedIter;
use hayro_interpret::hayro_syntax::object::{
    Array, Dict as HayroDict, Object as HayroObject, ObjectIdentifier, Stream as HayroStream,
};
use hayro_interpret::hayro_syntax::page::Resources;
use hayro_interpret::kurbo::BezPath;
use hayro_interpret::kurbo::{Affine, Point, Rect as KurboRect};
use hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageData, ImageDrawProps,
    InterpreterCache, InterpreterSettings, SoftMask, interpret,
};
use sealwax_core::{Dict, Document, Limits, Name, ObjId, Object, Rect, Stream};

use crate::area::{covered, has_surface};
use crate::coded::CodedImage;
use crate::images::stream_of;
use crate::outline::{Outline, Pen};
use crate::scan::{Op, Operand, dict_entries, object_end, operands, operator, operators};
use crate::timed::Timed;
use clipped::{TextClips, clip_nothing};
use forms::{Draw, Mask, MaskKey};
use inked::InkKey;
use paths::{Built, is_of_patterns};
use shown::{Showing, Shown, number_text};
use written::{Drawn, Kind, Names, fresh_name, replaced, rewrite_content};

mod clipped;
mod forms;
mod inked;
mod paths;
mod resized;
mod shown;
mod written;

/// How deep form XObjects are followed.
const MAX_DEPTH: usize = 12;
/// How many graphics states are followed, saved one in another: hayro keeps 65,535, those it
/// saves around each form included, and restores none past them.
const MAX_SAVED: usize = 65_000;
/// The most pixels an image is decoded with to blank some (a page scanned at 600 dpi has 35
/// million): a larger one under an area is taken out whole.
const MAX_BLANKED_PIXELS: u64 = 1 << 26;
/// The texts that stand for content (ISO 32000-1, 14.9.3 to 14.9.5): read in its place, they go
/// when some of it does.
const STANDS_FOR: [&[u8]; 3] = [b"ActualText", b"Alt", b"E"];
/// How many structure elements are climbed from one tied to content, and how deep a number tree
/// is followed and how many of its nodes are read.
const MAX_ANCESTORS: usize = 256;
const MAX_TREE_DEPTH: usize = 32;
const MAX_TREE_NODES: usize = 4096;

/// What [`redact`] took out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct Redacted {
    /// Glyphs taken out.
    pub glyphs: usize,
    /// Text-showing operators written again.
    pub operators: usize,
    /// Form XObjects written anew for the page, groups of soft masks included.
    pub forms: usize,
    /// Strings taken out whole because their font could not be read: where each glyph lies is
    /// not known, only where the string starts.
    pub strings_unread: usize,
    /// Images drawn under an area, written anew with their pixels there blanked.
    pub images: usize,
    /// Images drawn under an area and taken out whole: asked for, or not decoded.
    pub images_removed: usize,
    /// Paths painted under an area, taken out.
    pub paths: usize,
    /// Dictionaries that lost the texts standing for content taken out (`/ActualText`, `/Alt`,
    /// `/E`): the properties of the marked-content sequences it was in, and the structure
    /// elements those are tied to, with their ancestors.
    pub replacement_texts: usize,
}

/// What becomes of an image drawn under an area.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImageRedaction {
    /// Its pixels under the areas blanked (made black, transparent where it has a soft mask), the
    /// rest kept: the image is written anew, in RGB or gray, 8 bits per component.
    #[default]
    Pixels,
    /// Taken out whole.
    Remove,
    /// Left as it is.
    Keep,
}

/// Which paths painted over an area are taken out (a clipping path keeps clipping).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PathRedaction {
    /// Those the areas touch, even in part: a line crossing an area goes whole, on both sides.
    /// A shape painted with a tiling pattern goes so whatever is asked (see [`redact`]).
    #[default]
    Touched,
    /// Those an area covers whole: a table's border crossing an area stays, a box drawn inside
    /// it goes.
    Covered,
    /// None.
    Keep,
}

/// What [`redact`] takes out under the areas, besides the text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RedactOptions {
    pub images: ImageRedaction,
    pub paths: PathRedaction,
}

impl RedactOptions {
    #[must_use]
    pub fn images(mut self, images: ImageRedaction) -> Self {
        self.images = images;
        self
    }

    #[must_use]
    pub fn paths(mut self, paths: PathRedaction) -> Self {
        self.paths = paths;
        self
    }
}

/// Take out of page `page_index` (from 0) what it draws under `areas`, rectangles in the page's
/// default user space (unrotated, y up), its form XObjects' included (see the module): the
/// glyphs, the images' pixels (or whole images, as `options` asks), the paths painted over an
/// area, and the texts standing for them. The soft masks it sets are redacted the same way, but for
/// a shape filled around a whole area, which stays: without it, nothing painted through the mask
/// would show anywhere. Annotations are left as they are: flatten them first
/// to redact what they show.
///
/// A shape painted with a tiling pattern that an area touches goes whole, whatever
/// `options.paths` asks: the pattern draws content (images, text) that would show there. A
/// pattern, image or form the page no longer paints leaves its resources.
///
/// A document that lost content is marked redacted ([`Document::mark_redacted`]): it refuses an
/// incremental save, which would keep the bytes it was opened from. A full save alone still
/// keeps what the rest of the document reaches: another page drawing the same image, the
/// structure tree tying an image's original by an object reference. Follow with
/// [`Document::rebuilt_for_redaction`] and a full save: it keeps the pages alone, and leaves the
/// structure tree behind, so that a tagged document is no longer tagged.
///
/// # Errors
/// [`sealwax_core::Error::InvalidArgument`] for a page the document does not have or an area
/// that is not finite; what [`Document::check_page`] refuses (the limits, the deadline);
/// [`sealwax_core::Error::Malformed`] for a content stream of the page that cannot be decoded
/// (it would be lost); as [`Document::save_incremental`] for a modified document read again;
/// [`sealwax_core::Error::LimitExceeded`] when a new object cannot be numbered.
pub fn redact(
    doc: &mut Document,
    page_index: usize,
    areas: &[Rect],
    options: &RedactOptions,
) -> sealwax_core::Result<Redacted> {
    let Some(Some(page_id)) = doc.page_ids().get(page_index).copied() else {
        return Err(sealwax_core::Error::InvalidArgument { what: "page index" });
    };
    if !areas
        .iter()
        .all(|a| [a.x1, a.y1, a.x2, a.y2].iter().all(|v| v.is_finite()))
    {
        return Err(sealwax_core::Error::InvalidArgument {
            what: "redaction area",
        });
    }
    doc.check_time()?;
    let areas: Vec<KurboRect> = areas
        .iter()
        .map(|a| KurboRect::new(a.x1, a.y1, a.x2, a.y2).abs())
        .filter(|a| a.area() > 0.0)
        .collect();
    if areas.is_empty() {
        return Ok(Redacted::default());
    }
    // hayro reads the document as it stands: a modified one is read again, its objects keeping
    // their numbers.
    let reread;
    let reader: &Document = if doc.is_modified() {
        reread = doc.reopened_keeping_numbers()?;
        &reread
    } else {
        doc
    };
    reader.check_page(page_index)?;
    let content = page_content(reader, page_id)?;
    let plan = plan(reader, page_index, &content, &areas, *options)?;
    if plan.shown.is_empty() && plan.cuts.is_empty() && plan.images.is_empty() {
        return Ok(Redacted::default());
    }
    doc.try_edit(|doc| {
        let done = write(doc, page_id, &content, plan)?;
        doc.mark_redacted();
        Ok(done)
    })
}

/// The properties written in `BDC` operator `op`.
fn inline_properties(content: &[u8], op: &Op) -> Properties {
    let operands = &content[op.start..op.operator.start];
    // The last dictionary is the one read; a text in another would still be in the file.
    let mut entries = Vec::new();
    let mut mcid = None;
    let mut at = 0;
    while at < operands.len() {
        if let Some((found, _)) = dict_entries(operands, at) {
            mcid = found
                .iter()
                .find(|entry| entry.key == b"MCID")
                .and_then(|entry| std::str::from_utf8(&operands[entry.value.clone()]).ok())
                .and_then(|value| value.trim().parse().ok());
            entries.extend(found);
        }
        at = object_end(operands, at);
    }
    let cuts: Vec<Replacement> = entries
        .into_iter()
        .filter(|entry| STANDS_FOR.contains(&entry.key.as_slice()))
        .map(|entry| (entry.whole, Vec::new()))
        .collect();
    let stripped = (!cuts.is_empty()).then(|| {
        let mut out = replaced(operands, cuts);
        out.push(b' ');
        out.extend_from_slice(&content[op.operator.clone()]);
        (op.start..op.end, out)
    });
    Properties::Inline { mcid, stripped }
}

/// A content stream can be rewritten only if every declared filter was understood.
fn decoded_content<'a>(stream: &HayroStream<'a>) -> sealwax_core::Result<Cow<'a, [u8]>> {
    let dict = stream.dict();
    if dict.contains_key(b"F") {
        return Err(sealwax_core::Error::Unsupported {
            what: "redacting external stream content",
        });
    }
    let declared = match dict.get::<HayroObject<'_>>(b"Filter") {
        None if !dict.contains_key(b"Filter") => 0,
        Some(HayroObject::Null(_)) => 0,
        Some(HayroObject::Name(_)) => 1,
        Some(HayroObject::Array(filters)) => filters.raw_iter().count(),
        _ => return Err(sealwax_core::Error::Malformed),
    };
    if declared != stream.filters().len() {
        return Err(sealwax_core::Error::Unsupported {
            what: "redacting a stream with an unknown filter",
        });
    }
    stream
        .decoded_data()
        .map_err(|_| sealwax_core::Error::Malformed)
}

/// The page's content: its streams decoded, joined by line feeds.
fn page_content(doc: &Document, page: ObjId) -> sealwax_core::Result<Vec<u8>> {
    let Some(Object::Dict(dict)) = doc.object(page)? else {
        return Err(sealwax_core::Error::Malformed);
    };
    let stream_ids = |items: &[Object]| {
        items
            .iter()
            .map(Object::as_ref_id)
            .collect::<Option<Vec<_>>>()
            .ok_or(sealwax_core::Error::Malformed)
    };
    let ids: Vec<ObjId> = match dict.get(b"Contents") {
        Some(Object::Ref(id)) => match doc.object(*id)? {
            Some(Object::Array(items)) => stream_ids(&items)?,
            _ => vec![*id],
        },
        Some(Object::Array(items)) => stream_ids(items)?,
        Some(Object::Null) | None => Vec::new(),
        _ => return Err(sealwax_core::Error::Malformed),
    };
    let mut out = Vec::new();
    for id in ids {
        // A stream that cannot be read would be lost from the content written anew.
        let stream = doc
            .hayro()
            .xref()
            .get::<HayroStream<'_>>(ObjectIdentifier {
                obj_number: id.number,
                gen_number: i32::from(id.generation),
            })
            .ok_or(sealwax_core::Error::Malformed)?;
        let data = decoded_content(&stream)?;
        out.extend_from_slice(&data);
        out.push(b'\n');
    }
    Ok(out)
}

/// A content read: the page's, or that of a form XObject where one `Do` draws it (a form drawn
/// twice is read twice, and redacted where each drawing puts it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Source {
    Page,
    Draw(usize),
}

/// What redacting a page changes.
#[derive(Default)]
struct Plan {
    /// The operators to write again, by content and by their range in it.
    shown: HashMap<Source, Vec<(Range<usize>, Shown)>>,
    /// The forms drawn, in the order they are met: a form after the one drawing it.
    draws: Vec<Draw>,
    /// The forms read, and their content decoded.
    forms: HashMap<ObjId, Vec<u8>>,
    /// Operators taken out or written otherwise (paths, images removed), by content.
    cuts: HashMap<Source, Vec<Replacement>>,
    /// Images drawn under an area, by content: the `Do` or inline image, and the image anew.
    images: HashMap<Source, Vec<(Range<usize>, Blanked)>>,
    paths: usize,
    images_removed: usize,
    /// The marked-content sequences met (`BDC`).
    sequences: Vec<Sequence>,
    /// The patterns what was taken out painted with, and those what stays paints with, by the
    /// content whose resources name them.
    patterns_taken: HashMap<Source, HashSet<Vec<u8>>>,
    patterns_kept: HashMap<Source, HashSet<Vec<u8>>>,
    /// The operators making a pattern the colour (`scn`, `SCN`), by content: their range, the
    /// pattern's name, and whether for strokes.
    pattern_sets: HashMap<Source, Vec<PatternSet>>,
    /// The `/StructParent` of the images and forms that lost content: the keys of the structure
    /// elements an object reference ties them to.
    struct_parents: Vec<i64>,
    /// What the procedures of Type 3 glyphs without resources of their own name, by the content
    /// whose resources they draw with.
    borrowed: HashMap<Source, Names>,
}

/// A marked-content sequence, and whether content of it was taken out.
#[derive(Debug, Clone)]
struct Sequence {
    source: Source,
    properties: Properties,
    lost: bool,
}

/// The properties of a marked-content sequence.
#[derive(Debug, Clone)]
enum Properties {
    /// Written in its `BDC`: its `/MCID`, and the operator written without the texts standing
    /// for content, when it has some.
    Inline {
        mcid: Option<i64>,
        stripped: Option<(Range<usize>, Vec<u8>)>,
    },
    /// Named in the resources' `/Properties`.
    Named(Vec<u8>),
}

/// An operator making a pattern the colour: its range, the pattern's name, and whether for
/// strokes (`SCN`).
type PatternSet = (Range<usize>, Vec<u8>, bool);

/// Bytes of a content, and what is written in their place.
type Replacement = (Range<usize>, Vec<u8>);

/// An image whose pixels under the areas are blanked: its samples as decoded, until they are
/// blanked; then compressed (`FlateDecode`), so that a page of many images does not hold them
/// all decoded. A stencil mask is then 1 bit per pixel, 0 painting.
#[derive(Debug, Clone)]
struct Blanked {
    width: u32,
    height: u32,
    /// 3 (RGB), 1 (gray), 0 (a stencil mask: 1 marks painted).
    channels: u8,
    data: Vec<u8>,
    /// The soft mask, its own size.
    alpha: Option<(u32, u32, Vec<u8>)>,
    interpolate: bool,
}

/// The text state, as far as placing glyphs goes (ISO 32000-1, 9.3).
#[derive(Clone)]
struct State<'a> {
    ctm: Affine,
    pen: Pen,
    font: Option<Font<'a>>,
    /// The box of a Type 3 font, in its glyph space.
    font_box: Option<[f64; 4]>,
    /// The `Tf` that set it, in the content being read; `None` when anything else did.
    font_set: Option<Range<usize>>,
    /// Its number.
    font_id: Option<ObjectIdentifier>,
    size: f64,
    char_space: f64,
    word_space: f64,
    scale: f64,
    leading: f64,
    rise: f64,
    /// Whether a line is drawn around the glyphs, and whether they clip (`Tr`).
    strokes_text: bool,
    clips_text: bool,
    /// Whether what is drawn is a soft mask.
    in_mask: bool,
    /// The text matrix and the text line matrix: hayro saves them with the rest, and a form
    /// drawn in a text object starts from them.
    tm: Affine,
    tlm: Affine,
    /// The patterns the fill and the stroke colours are (`scn`, `SCN`): a form inherits them.
    fill_pattern: Option<PatternColour>,
    stroke_pattern: Option<PatternColour>,
}

/// A pattern made the colour, as the content that did it named it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct PatternColour {
    name: Vec<u8>,
    /// The content whose resources name it.
    scope: Source,
    /// A tiling pattern, which draws content.
    tiled: bool,
}

impl Default for State<'_> {
    fn default() -> Self {
        Self {
            ctm: Affine::IDENTITY,
            pen: Pen::default(),
            font: None,
            font_box: None,
            font_set: None,
            font_id: None,
            // hayro's, when no font size is set.
            size: 1.0,
            char_space: 0.0,
            word_space: 0.0,
            scale: 1.0,
            leading: 0.0,
            rise: 0.0,
            strokes_text: false,
            clips_text: false,
            in_mask: false,
            tm: Affine::IDENTITY,
            tlm: Affine::IDENTITY,
            fill_pattern: None,
            stroke_pattern: None,
        }
    }
}

struct Walker<'a, 'r> {
    areas: &'r [KurboRect],
    options: RedactOptions,
    /// The document's, an image decoded with at most [`MAX_BLANKED_PIXELS`].
    limits: Limits,
    /// The pixels still to decode for this page: four of the largest images, then images under
    /// an area are taken out whole.
    budget: u64,
    pdf: &'a Pdf,
    cache: InterpreterCache<'a>,
    fonts: FontCache<'a>,
    settings: InterpreterSettings,
    plan: Plan,
    /// Shown operators of each stream, by operator index, while it is read.
    shown: HashMap<Source, HashMap<usize, (Range<usize>, Shown)>>,
    /// The text objects that show text clipping, and the operators of the one open in each content.
    text_clips: TextClips,
    open_clips: HashMap<Source, Vec<usize>>,
    /// The marked-content sequences open, through the forms drawn: indexes into the plan's
    /// sequences (`None` for a `BMC`, which has no properties).
    marked: Vec<Option<usize>>,
    /// The graphics states saved, through the forms drawn.
    saved: usize,
    /// How many times something was taken out.
    taken: usize,
    /// The soft masks read, and the boxes of the Type 3 glyphs.
    masks: HashMap<MaskKey, Mask>,
    inks: HashMap<InkKey, Option<KurboRect>>,
}

fn object_id(id: ObjectIdentifier) -> ObjId {
    ObjId {
        number: id.obj_number,
        generation: u16::try_from(id.gen_number).unwrap_or(0),
    }
}

fn plan(
    reader: &Document,
    page_index: usize,
    content: &[u8],
    areas: &[KurboRect],
    options: RedactOptions,
) -> sealwax_core::Result<Plan> {
    let pdf = reader.hayro();
    let pages = pdf.pages();
    let Some(page) = pages.get(page_index) else {
        return Err(sealwax_core::Error::InvalidArgument { what: "page index" });
    };
    let mut limits = *reader.limits();
    limits.max_image_pixels = limits.max_image_pixels.min(MAX_BLANKED_PIXELS);
    let mut walker = Walker {
        areas,
        options,
        limits,
        budget: 4 * limits.max_image_pixels,
        pdf,
        cache: InterpreterCache::new(),
        fonts: FontCache::new(),
        settings: InterpreterSettings::default(),
        plan: Plan::default(),
        shown: HashMap::new(),
        text_clips: HashMap::new(),
        open_clips: HashMap::new(),
        marked: Vec::new(),
        saved: 0,
        taken: 0,
        masks: HashMap::new(),
        inks: HashMap::new(),
    };
    walker.walk(Source::Page, content, page.resources(), State::default(), 0)?;
    walker.limits.check_time()?;
    let mut plan = walker.plan;
    for (source, ops) in walker.shown {
        if let Some(clips) = walker.text_clips.remove(&source) {
            clip_nothing(&mut plan, source, clips, &ops);
        }
        let mut kept: Vec<(Range<usize>, Shown)> = ops
            .into_values()
            .filter(|(_, shown)| !shown.removed.is_empty())
            .collect();
        kept.sort_by_key(|(range, _)| range.start);
        if !kept.is_empty() {
            plan.shown.insert(source, kept);
        }
    }
    Ok(plan)
}

impl<'a> Walker<'a, '_> {
    fn font(&self, dict: &HayroDict<'a>) -> Option<Font<'a>> {
        self.fonts.font(
            dict,
            &self.settings.font_resolver,
            &self.settings.cmap_resolver,
        )
    }

    fn set_font(&self, dict: Option<&HayroDict<'a>>, state: &mut State<'a>) {
        state.font = dict.and_then(|dict| self.font(dict));
        state.font_id = dict.and_then(HayroDict::obj_id);
        state.font_box = dict.and_then(|dict| dict.get::<[f64; 4]>(b"FontBBox"));
    }

    /// The font graphics state `graphics` sets, if it sets one.
    fn set_font_from(&self, graphics: &HayroDict<'a>, state: &mut State<'a>) {
        let Some(font) = graphics.get::<Array<'a>>(b"Font") else {
            return;
        };
        let mut items = font.iter::<hayro_interpret::hayro_syntax::object::Object<'a>>();
        let dict = items.next().and_then(|o| o.into_dict());
        let size = items.next().and_then(|o| o.into_f32()).map(f64::from);
        if let (Some(dict), Some(size)) = (dict, size) {
            state.size = size;
            self.set_font(Some(&dict), state);
            state.font_set = None;
        }
    }

    /// The font hayro draws with when none is set, or the one set cannot be read: Helvetica.
    fn fallback(&self) -> Option<Font<'a>> {
        self.fonts.standard_font(
            hayro_font::StandardFont::Helvetica,
            &self.settings.font_resolver,
        )
    }

    #[allow(clippy::too_many_lines)]
    fn walk(
        &mut self,
        source: Source,
        content: &[u8],
        resources: &Resources<'a>,
        initial: State<'a>,
        depth: usize,
    ) -> sealwax_core::Result<()> {
        let mut state = initial;
        let mut stack: Vec<State<'a>> = Vec::new();
        let mut path = Built::default();
        // The sequences open when this content starts are its drawing's; those it leaves open
        // close with it.
        let base = self.marked.len();
        for (index, op) in operators(content).iter().enumerate() {
            let operator = &*operator(content, op);
            let args = operands(content, op);
            self.note_clipping(source, (index, op), operator, &state);
            let number = |at: usize| -> Option<f64> {
                match args.get(at) {
                    Some(Operand::Number(n)) => Some(*n),
                    _ => None,
                }
            };
            if matches!(operator, b"m" | b"l" | b"c" | b"v" | b"y" | b"re" | b"h") {
                path.ops.push(op.start..op.end);
                let numbers: Vec<f64> = (0..args.len()).filter_map(number).collect();
                let outline = path.outline.get_or_insert_with(Outline::default);
                outline.add(operator, &numbers, state.ctm);
                continue;
            }
            match operator {
                b"W" | b"W*" => path.clip = Some(op.start..op.end),
                b"S" | b"s" | b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" | b"n" => {
                    let path = std::mem::take(&mut path);
                    self.paint(source, (content, op), operator, path, &state);
                }
                b"scn" | b"SCN" => {
                    // hayro ignores a colour of anything but numbers and a name.
                    if !args
                        .iter()
                        .all(|arg| matches!(arg, Operand::Number(_) | Operand::Name(_)))
                    {
                        continue;
                    }
                    let name = args.iter().rev().find_map(|arg| match arg {
                        Operand::Name(name) => Some(name.clone()),
                        _ => None,
                    });
                    let stroke = operator == b"SCN";
                    if let Some(name) = &name {
                        self.plan.pattern_sets.entry(source).or_default().push((
                            op.start..op.end,
                            name.clone(),
                            stroke,
                        ));
                    }
                    // Looked up here, in the resources of the content that names it: a form
                    // drawn next paints with it from resources of its own.
                    let colour = name.map(|name| PatternColour {
                        tiled: resources
                            .patterns
                            .get::<HayroStream<'a>>(name.as_slice())
                            .is_some(),
                        name,
                        scope: resources_source(&self.plan, source),
                    });
                    if stroke {
                        state.stroke_pattern = colour;
                    } else {
                        state.fill_pattern = colour;
                    }
                }
                // hayro keeps the pattern set when the colour space is still one of patterns.
                b"cs" | b"CS" if matches!(args.last(), Some(Operand::Name(name)) if is_of_patterns(name, resources)) =>
                    {}
                b"sc" | b"cs" | b"g" | b"rg" | b"k" => state.fill_pattern = None,
                b"SC" | b"CS" | b"G" | b"RG" | b"K" => state.stroke_pattern = None,
                b"w" | b"J" | b"j" | b"M" => state.pen.set(operator, number(0)),
                b"BMC" => self.marked.push(None),
                b"BDC" => {
                    // After the tag; `/Span /P 7 BDC` still names the texts of `/P`.
                    let named = args.iter().skip(1).rev().find_map(|arg| match arg {
                        Operand::Name(name) => Some(name.clone()),
                        _ => None,
                    });
                    let properties = match (args.last(), named) {
                        (Some(Operand::Other), _) | (_, None) => inline_properties(content, op),
                        (_, Some(name)) => Properties::Named(name),
                    };
                    self.marked.push(Some(self.plan.sequences.len()));
                    self.plan.sequences.push(Sequence {
                        source,
                        properties,
                        lost: false,
                    });
                }
                b"EMC" => {
                    if self.marked.len() > base {
                        self.marked.pop();
                    }
                }
                b"BI" => {
                    // Without its end, what follows is not drawn by hayro, but may be by others.
                    if !content[..op.end].ends_with(b"EI") {
                        return Err(sealwax_core::Error::Malformed);
                    }
                    let before = self.taken;
                    self.image(source, op, &content[op.start..op.end], resources, &state);
                    let used = state.fill_pattern.clone().into_iter().collect();
                    self.used_patterns(used, self.taken != before);
                }
                b"q" => {
                    if self.saved >= MAX_SAVED {
                        return Err(sealwax_core::Error::LimitExceeded {
                            what: "redaction saved states",
                        });
                    }
                    self.saved += 1;
                    stack.push(state.clone());
                }
                b"Q" => {
                    if let Some(saved) = stack.pop() {
                        self.saved -= 1;
                        state = saved;
                    }
                }
                b"cm" => {
                    if let [Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)] =
                        [0, 1, 2, 3, 4, 5].map(number)
                    {
                        state.ctm *= Affine::new([a, b, c, d, e, f]);
                    }
                }
                b"BT" => {
                    state.tm = Affine::IDENTITY;
                    state.tlm = Affine::IDENTITY;
                }
                b"Td" | b"TD" => {
                    if let (Some(x), Some(y)) = (number(0), number(1)) {
                        if operator == b"TD" {
                            state.leading = -y;
                        }
                        state.tlm *= Affine::translate((x, y));
                        state.tm = state.tlm;
                    }
                }
                b"Tm" => {
                    if let [Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)] =
                        [0, 1, 2, 3, 4, 5].map(number)
                    {
                        state.tlm = Affine::new([a, b, c, d, e, f]);
                        state.tm = state.tlm;
                    }
                }
                b"T*" => {
                    state.tlm *= Affine::translate((0.0, -state.leading));
                    state.tm = state.tlm;
                }
                b"Tc" => state.char_space = number(0).unwrap_or(state.char_space),
                b"Tw" => state.word_space = number(0).unwrap_or(state.word_space),
                b"Tz" => state.scale = number(0).map_or(state.scale, |s| s / 100.0),
                b"TL" => state.leading = number(0).unwrap_or(state.leading),
                b"Ts" => state.rise = number(0).unwrap_or(state.rise),
                b"Tr" => {
                    let mode = number(0).map(f64::trunc);
                    state.strokes_text = [1.0, 2.0, 5.0, 6.0].map(Some).contains(&mode);
                    state.clips_text = mode.is_some_and(|mode| (4.0..=7.0).contains(&mode));
                }
                b"Tf" => {
                    if let (Some(Operand::Name(name)), Some(size)) = (args.first(), number(1)) {
                        state.size = size;
                        state.font_set = Some(op.start..op.end);
                        let font = resources.fonts.get::<HayroDict<'a>>(name.as_slice());
                        self.set_font(font.as_ref(), &mut state);
                    }
                }
                // A graphics state may set the font (`/Font [font size]`).
                b"gs" => {
                    if let Some(Operand::Name(name)) = args.first()
                        && let Some(graphics) =
                            resources.ext_g_states.get::<HayroDict<'a>>(name.as_slice())
                    {
                        state.pen.set_from(&graphics);
                        self.set_font_from(&graphics, &mut state);
                        self.set_mask(source, op, name, resources, &state, depth)?;
                    }
                }
                b"Tj" | b"TJ" | b"'" | b"\"" => {
                    // hayro ignores it whole without what it shows: the line stays too.
                    let shown: Vec<Operand> = match (operator, args.last()) {
                        (b"TJ", Some(Operand::Array(items))) => items.clone(),
                        (_, Some(Operand::String(bytes))) => vec![Operand::String(bytes.clone())],
                        _ => continue,
                    };
                    let before = state.tm;
                    let mut prefix = Vec::new();
                    if operator == b"\"" {
                        let (Some(aw), Some(ac)) = (number(0), number(1)) else {
                            continue;
                        };
                        state.word_space = aw;
                        state.char_space = ac;
                        prefix.extend_from_slice(
                            format!("{} Tw {} Tc ", number_text(aw), number_text(ac)).as_bytes(),
                        );
                    }
                    if matches!(operator, b"'" | b"\"") {
                        state.tlm *= Affine::translate((0.0, -state.leading));
                        state.tm = state.tlm;
                        prefix.extend_from_slice(b"T* ");
                    }
                    let showing = Showing {
                        content,
                        index,
                        op,
                        prefix,
                    };
                    self.show(source, showing, &shown, resources, &mut state);
                    if operator == b"TJ" && matches!(args.last(), Some(Operand::String(_))) {
                        // Some readers draw a string given to `TJ`; hayro does not.
                        state.tm = before;
                    }
                    let used: Vec<PatternColour> =
                        [state.fill_pattern.clone(), state.stroke_pattern.clone()]
                            .into_iter()
                            .flatten()
                            .collect();
                    if !used.is_empty() {
                        // Painted with them while any of its glyphs stays.
                        let whole = self
                            .shown
                            .get(&source)
                            .and_then(|ops| ops.get(&index))
                            .is_none_or(|(_, shown)| shown.is_gone());
                        self.used_patterns(used, whole);
                    }
                }
                b"Do" => {
                    let Some(Operand::Name(name)) = args.first() else {
                        return Err(sealwax_core::Error::Malformed);
                    };
                    let Some(stream) = resources.x_objects.get::<HayroStream<'a>>(name.as_slice())
                    else {
                        return Err(sealwax_core::Error::Malformed);
                    };
                    let dict = stream.dict();
                    let subtype =
                        dict.get::<hayro_interpret::hayro_syntax::object::Name>(b"Subtype");
                    let tied = dict.get::<i32>(b"StructParent").map(i64::from);
                    if subtype.as_ref().is_some_and(|s| s.as_ref() == b"Image") {
                        let before = self.taken;
                        self.image(source, op, &content[op.start..op.end], resources, &state);
                        let used = state.fill_pattern.clone().into_iter().collect();
                        self.used_patterns(used, self.taken != before);
                        if self.taken != before {
                            self.plan.struct_parents.extend(tied);
                        }
                        continue;
                    }
                    if subtype.is_none_or(|subtype| subtype.as_ref() != b"Form") {
                        return Err(sealwax_core::Error::Unsupported {
                            what: "redacting an unknown XObject",
                        });
                    }
                    let before = self.taken;
                    let drawing = (source, op, None);
                    self.draw(drawing, &stream, resources, state.clone(), depth)?;
                    if self.taken != before {
                        self.plan.struct_parents.extend(tied);
                    }
                }
                _ => {}
            }
        }
        self.marked.truncate(base);
        self.saved -= stack.len();
        Ok(())
    }

    /// Content of the sequences open was taken out.
    fn lose(&mut self) {
        self.taken += 1;
        for index in self.marked.iter().flatten() {
            self.plan.sequences[*index].lost = true;
        }
    }

    /// The patterns `used` painted what was drawn, which was taken out or stays: noted for the
    /// content whose resources name each.
    fn used_patterns(&mut self, used: Vec<PatternColour>, taken: bool) {
        let set = if taken {
            &mut self.plan.patterns_taken
        } else {
            &mut self.plan.patterns_kept
        };
        for colour in used {
            set.entry(colour.scope).or_default().insert(colour.name);
        }
    }

    /// An image drawn (`drawing` is its `Do`, or the inline image itself): under an area, its
    /// pixels there blanked, or the image taken out, as the options ask.
    fn image(
        &mut self,
        source: Source,
        op: &Op,
        drawing: &[u8],
        resources: &Resources<'a>,
        state: &State<'a>,
    ) {
        let corners = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)]
            .map(|(x, y)| state.ctm * Point::new(x, y));
        if self.options.images == ImageRedaction::Keep || !covered(&corners, self.areas) {
            return;
        }
        // Without a surface, the pixels under an area cannot be told from the others.
        let grabbed = if self.options.images == ImageRedaction::Pixels && has_surface(state.ctm) {
            self.grab(drawing, resources).filter(|image| {
                let pixels = u64::from(image.width) * u64::from(image.height);
                let within = pixels <= self.budget;
                self.budget = self.budget.saturating_sub(pixels);
                within
            })
        } else {
            None
        };
        let Some(mut image) = grabbed else {
            // Not decoded, or to be taken out: taken out whole.
            self.plan
                .cuts
                .entry(source)
                .or_default()
                .push((op.start..op.end, Vec::new()));
            self.plan.images_removed += 1;
            self.lose();
            return;
        };
        // The areas in the image's unit square, then in its pixels: the first row on top.
        let inverse = state.ctm.inverse();
        for area in self.areas {
            let corners = [
                Point::new(area.x0, area.y0),
                Point::new(area.x1, area.y0),
                Point::new(area.x0, area.y1),
                Point::new(area.x1, area.y1),
            ]
            .map(|p| inverse * p);
            let (mut u0, mut v0, mut u1, mut v1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
            for p in corners {
                (u0, v0, u1, v1) = (u0.min(p.x), v0.min(p.y), u1.max(p.x), v1.max(p.y));
            }
            let region = (u0.max(0.0), v0.max(0.0), u1.min(1.0), v1.min(1.0));
            if !(region.2 > region.0 && region.3 > region.1) {
                continue;
            }
            blank(
                &mut image.data,
                image.width,
                image.height,
                image.channels,
                region,
            );
            if let Some((width, height, alpha)) = image.alpha.as_mut() {
                blank(alpha, *width, *height, 1, region);
            }
        }
        if image.channels == 0 {
            image.data = packed_stencil(&image.data, image.width);
        }
        image.data = compressed(&image.data);
        if let Some((_, _, alpha)) = image.alpha.as_mut() {
            *alpha = compressed(alpha);
        }
        self.plan
            .images
            .entry(source)
            .or_default()
            .push((op.start..op.end, image));
        self.lose();
    }

    /// The pixels of the image `drawing` draws, as hayro decodes them for rendering.
    fn grab(&self, drawing: &[u8], resources: &Resources<'a>) -> Option<Blanked> {
        let mut grabber = Grabber {
            limits: self.limits,
            found: None,
        };
        let mut context = Context::new(
            Affine::IDENTITY,
            KurboRect::new(-1e9, -1e9, 1e9, 1e9),
            &self.cache,
            self.pdf.xref(),
            InterpreterSettings::default(),
        );
        let _ = catch_unwind(AssertUnwindSafe(|| {
            interpret(
                TypedIter::new(drawing),
                resources,
                &mut context,
                &mut Timed::new(&mut grabber, &self.limits),
            );
        }));
        grabber.found
    }
}

/// Blank the pixels of `region` (of the unit square, y up) in `data`: `channels` samples of 8 bits
/// per pixel (0 for a stencil of one sample per pixel, 1 marking painted, made 0).
fn blank(data: &mut [u8], width: u32, height: u32, channels: u8, region: (f64, f64, f64, f64)) {
    let (u0, v0, u1, v1) = region;
    let (w, h) = (f64::from(width), f64::from(height));
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let span = |a: f64, b: f64, size: f64| -> (usize, usize) {
        (
            (a * size).floor().max(0.0) as usize,
            (b * size).ceil().min(size) as usize,
        )
    };
    let (x0, x1) = span(u0, u1, w);
    // The first row is the top of the unit square.
    let (y0, y1) = span(1.0 - v1, 1.0 - v0, h);
    let step = usize::from(channels.max(1));
    let row = width as usize * step;
    for y in y0..y1 {
        let start = y * row + x0 * step;
        let end = (y * row + x1 * step).min(data.len());
        if start < end {
            data[start..end].fill(0);
        }
    }
}

/// A device keeping the first image drawn, decoded, when it is within `limits`.
struct Grabber {
    limits: Limits,
    found: Option<Blanked>,
}

impl<'a> Device<'a> for Grabber {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_glyph_run(&mut self, _: &GlyphRun<'_, 'a>, _: DrawProps<'a>, _: &DrawMode) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}

    fn draw_image(&mut self, image: Image<'a, '_>, _: ImageDrawProps<'a>) {
        if self.found.is_some()
            || u64::from(image.width()) * u64::from(image.height()) > self.limits.max_image_pixels
            || CodedImage::check(stream_of(&image), &self.limits).is_err()
        {
            return;
        }
        match image {
            Image::Raster(raster) => raster.with_rgba(
                |data, alpha| {
                    let interpolate = data.interpolate();
                    let (width, height) = (data.width(), data.height());
                    let (channels, data) = match data {
                        ImageData::Rgb(rgb) => (3, rgb.data),
                        ImageData::Luma(luma) => (1, luma.data),
                    };
                    self.found = Some(Blanked {
                        width,
                        height,
                        channels,
                        data,
                        alpha: alpha.map(|a| (a.width, a.height, a.data)),
                        interpolate,
                    });
                },
                None,
            ),
            Image::Stencil(stencil) => stencil.with_stencil(
                |luma, _| {
                    self.found = Some(Blanked {
                        width: luma.width,
                        height: luma.height,
                        channels: 0,
                        data: luma.data,
                        alpha: None,
                        interpolate: luma.interpolate,
                    });
                },
                None,
            ),
        }
    }
}

/// A stencil of one sample per pixel (128 and over painted) as 1 bit per pixel, rows of whole
/// bytes, 0 painting.
fn packed_stencil(samples: &[u8], width: u32) -> Vec<u8> {
    let width = width as usize;
    let mut rows = Vec::with_capacity(samples.len() / 8 + 1);
    for row in samples.chunks(width.max(1)) {
        for byte in row.chunks(8) {
            let mut bits = 0xFFu8;
            for (at, value) in byte.iter().enumerate() {
                if *value >= 128 {
                    bits &= !(0x80 >> at);
                }
            }
            rows.push(bits);
        }
    }
    rows
}

/// `data` compressed with zlib.
fn compressed(data: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    // Writing into a Vec cannot fail.
    encoder
        .write_all(data)
        .and_then(|()| encoder.finish())
        .unwrap_or_default()
}

/// A stream of data already compressed with zlib.
fn compressed_stream(mut dict: Dict, data: Vec<u8>) -> Object {
    dict.insert("Filter", Name::from("FlateDecode"));
    Object::Stream(Stream { dict, data })
}

fn flate(mut dict: Dict, data: &[u8]) -> Object {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    // Writing into a Vec cannot fail.
    let compressed = encoder
        .write_all(data)
        .and_then(|()| encoder.finish())
        .unwrap_or_default();
    dict.remove(b"DecodeParms");
    dict.remove(b"Length");
    dict.insert("Filter", Name::from("FlateDecode"));
    Object::Stream(Stream {
        dict,
        data: compressed,
    })
}

/// Write the plan: the page's content anew where it loses text, and a copy of each form drawn
/// where a drawing loses text, its `Do` pointing to the copy under a name of its own.
#[expect(clippy::too_many_lines)]
fn write(
    doc: &mut Document,
    page: ObjId,
    content: &[u8],
    mut plan: Plan,
) -> sealwax_core::Result<Redacted> {
    let mut report = Redacted {
        paths: plan.paths,
        images_removed: plan.images_removed,
        images: plan.images.values().map(Vec::len).sum(),
        ..Redacted::default()
    };
    for ops in plan.shown.values() {
        for (_, shown) in ops {
            report.operators += 1;
            report.glyphs += shown.removed.len();
            report.strings_unread += usize::from(shown.unread);
        }
    }
    report.replacement_texts = unmark(doc, page, &mut plan)?;
    // The drawings to copy: those losing text, and those drawing them. A drawing comes after
    // the one drawing it.
    let touched = |source: &Source| {
        plan.shown.contains_key(source)
            || plan.cuts.contains_key(source)
            || plan.images.contains_key(source)
    };
    let mut changed: Vec<bool> = (0..plan.draws.len())
        .map(|draw| touched(&Source::Draw(draw)))
        .collect();
    for draw in (0..plan.draws.len()).rev() {
        if changed[draw]
            && let Source::Draw(parent) = plan.draws[draw].parent
        {
            changed[parent] = true;
        }
    }
    let Some(Object::Dict(mut page_dict)) = doc.object(page)? else {
        return Ok(report);
    };
    let page_resources = match page_dict.get(b"Resources").cloned() {
        Some(resources) => Some(resources),
        None => inherited_resources(doc, &page_dict)?,
    };
    // The names of the page's form XObjects, and of those its forms draw, are taken: a page
    // redacted twice keeps the copies of the first time.
    let mut used_names: HashSet<Vec<u8>> = HashSet::new();
    let mut taken = vec![page_resources.clone()];
    for entry in &plan.draws {
        if let Some(Object::Stream(stream)) = doc.object(entry.form)? {
            taken.push(stream.dict.get(b"Resources").cloned());
        }
    }
    for resources in taken.into_iter().flatten() {
        let resources = match resources {
            Object::Ref(id) => doc.object(id)?,
            other => Some(other),
        };
        let Some(resources) = resources.as_ref().and_then(Object::as_dict) else {
            continue;
        };
        for kind in [Kind::Object, Kind::State] {
            let named = dict_of(doc, resources.get(kind.key()))?;
            used_names.extend(named.iter().map(|(name, _)| name.as_bytes().to_vec()));
        }
    }
    // The drawings met last are written first, each before what draws it.
    let mut drawn = Drawn::new(&plan, content);
    for draw in (0..plan.draws.len()).rev() {
        if !changed[draw] {
            continue;
        }
        doc.check_time()?;
        let form = plan.draws[draw].form;
        let (Some(Object::Stream(stream)), Some(data)) = (doc.object(form)?, plan.forms.get(&form))
        else {
            return Err(sealwax_core::Error::Malformed);
        };
        let source = Source::Draw(draw);
        let resources = if plan.draws[draw].own_resources {
            stream.dict.get(b"Resources").cloned()
        } else {
            effective_resources(doc, &plan, plan.draws[draw].parent, page_resources.as_ref())?
        };
        let (data, resources) =
            rewrite_content(doc, &plan, source, data, resources, &drawn, &mut used_names)?;
        let mut dict = stream.dict.clone();
        if let Some(resources) = resources {
            dict.insert("Resources", resources);
        }
        let copy = doc.add_object(flate(dict, &data))?;
        let name = fresh_name(&mut used_names, draw);
        drawn.copies.insert(draw, (name, copy));
        report.forms += 1;
    }
    let draws_changed = changed
        .iter()
        .enumerate()
        .any(|(draw, c)| *c && plan.draws[draw].parent == Source::Page);
    if !touched(&Source::Page) && !draws_changed {
        return Ok(report);
    }
    let (data, resources) = rewrite_content(
        doc,
        &plan,
        Source::Page,
        content,
        page_resources,
        &drawn,
        &mut used_names,
    )?;
    let stream = doc.add_object(flate(Dict::new(), &data))?;
    page_dict.insert("Contents", Object::Ref(stream));
    if let Some(resources) = resources {
        page_dict.insert("Resources", resources);
    }
    doc.set_object(page, Object::Dict(page_dict));
    Ok(report)
}

/// The resources the content of `source` reads, as written: the page's, or a form's own, or
/// those its parent's content reads.
fn effective_resources(
    doc: &Document,
    plan: &Plan,
    mut source: Source,
    page: Option<&Object>,
) -> sealwax_core::Result<Option<Object>> {
    loop {
        match source {
            Source::Page => return Ok(page.cloned()),
            Source::Draw(draw) => {
                let entry = &plan.draws[draw];
                if entry.own_resources {
                    return Ok(match doc.object(entry.form)? {
                        Some(Object::Stream(stream)) => stream.dict.get(b"Resources").cloned(),
                        _ => None,
                    });
                }
                source = entry.parent;
            }
        }
    }
}

/// The dictionary `object` is or leads to; an empty one otherwise.
fn dict_of(doc: &Document, object: Option<&Object>) -> sealwax_core::Result<Dict> {
    Ok(match resolved(doc, object)? {
        Some(Object::Dict(dict)) => dict,
        _ => Dict::new(),
    })
}

/// Take the texts standing for content off the marked-content sequences that lost some, and off
/// the structure elements they are tied to; how many dictionaries lost them. Written in its
/// `BDC`, the operator is written again; named in the resources, or on a structure element, the
/// dictionary loses them where it is, for whatever else names it too: they stand for no content
/// that shows.
fn unmark(doc: &mut Document, page: ObjId, plan: &mut Plan) -> sealwax_core::Result<usize> {
    let mut count = 0;
    let mut tied: Vec<(Source, i64)> = Vec::new();
    let lost: Vec<Sequence> = plan.sequences.iter().filter(|s| s.lost).cloned().collect();
    for sequence in lost {
        match sequence.properties {
            Properties::Inline { mcid, stripped } => {
                if let Some(cut) = stripped {
                    plan.cuts.entry(sequence.source).or_default().push(cut);
                    count += 1;
                }
                tied.extend(mcid.map(|mcid| (sequence.source, mcid)));
            }
            Properties::Named(name) => {
                let Some(holder) = resources_holder(doc, plan, page, sequence.source)? else {
                    continue;
                };
                let mut mcid = None;
                let path: [&[u8]; 3] = [b"Resources", b"Properties", &name];
                let changed = edit_at(doc, holder, &path, &mut |dict| {
                    mcid = dict.get(b"MCID").and_then(Object::as_i64);
                    strip(dict)
                })?;
                count += usize::from(changed);
                tied.extend(mcid.map(|mcid| (sequence.source, mcid)));
            }
        }
    }
    let objects = plan.struct_parents.clone();
    Ok(count + untie(doc, plan, page, &tied, &objects)?)
}

/// Take the texts standing for content off `dict`: whether it had some.
fn strip(dict: &mut Dict) -> bool {
    let mut had = false;
    for key in STANDS_FOR {
        had |= dict.remove(key).is_some();
    }
    had
}

/// `object`, read through a reference.
fn resolved(doc: &Document, object: Option<&Object>) -> sealwax_core::Result<Option<Object>> {
    Ok(match object {
        Some(Object::Ref(id)) => doc.object(*id)?,
        other => other.cloned(),
    })
}

/// Change, with `edit`, the dictionary `path` leads to from object `id` (a dictionary or a
/// stream's), through references; written back where it lies. Whether `edit` changed it.
fn edit_at(
    doc: &mut Document,
    id: ObjId,
    path: &[&[u8]],
    edit: &mut dyn FnMut(&mut Dict) -> bool,
) -> sealwax_core::Result<bool> {
    match doc.object(id)? {
        Some(Object::Dict(mut dict)) => {
            let changed = edit_in(doc, &mut dict, path, edit)?;
            if changed {
                doc.set_object(id, Object::Dict(dict));
            }
            Ok(changed)
        }
        Some(Object::Stream(mut stream)) => {
            let changed = edit_in(doc, &mut stream.dict, path, edit)?;
            if changed {
                doc.set_object(id, Object::Stream(stream));
            }
            Ok(changed)
        }
        _ => Ok(false),
    }
}

fn edit_in(
    doc: &mut Document,
    dict: &mut Dict,
    path: &[&[u8]],
    edit: &mut dyn FnMut(&mut Dict) -> bool,
) -> sealwax_core::Result<bool> {
    let Some((first, rest)) = path.split_first() else {
        return Ok(edit(dict));
    };
    match dict.get(first).cloned() {
        Some(Object::Ref(id)) => edit_at(doc, id, rest, edit),
        Some(Object::Dict(mut inner)) => {
            let changed = edit_in(doc, &mut inner, rest, edit)?;
            if changed {
                dict.insert(Name::new(first.to_vec()), Object::Dict(inner));
            }
            Ok(changed)
        }
        _ => Ok(false),
    }
}

/// The object whose `/Resources` the content of `source` reads: the page, or the node of the
/// page tree it inherits them from; a form, or what draws it when it has none.
fn resources_holder(
    doc: &Document,
    plan: &Plan,
    page: ObjId,
    source: Source,
) -> sealwax_core::Result<Option<ObjId>> {
    if let Source::Draw(draw) = resources_source(plan, source) {
        return Ok(Some(plan.draws[draw].form));
    }
    let mut node = Some(page);
    let mut seen = HashSet::new();
    while let Some(id) = node {
        if !seen.insert(id) {
            break;
        }
        let Some(Object::Dict(dict)) = doc.object(id)? else {
            break;
        };
        if dict.get(b"Resources").is_some() {
            return Ok(Some(id));
        }
        node = dict.get(b"Parent").and_then(Object::as_ref_id);
    }
    Ok(None)
}

/// Take the texts standing for content off the structure elements the sequences `tied` (their
/// content, their `/MCID`) and the objects whose `/StructParent` is in `objects` are tied to by
/// the structure tree's `/ParentTree`, and off the elements above them, whose texts stand for
/// their children's content too; how many lost some.
fn untie(
    doc: &mut Document,
    plan: &Plan,
    page: ObjId,
    tied: &[(Source, i64)],
    objects: &[i64],
) -> sealwax_core::Result<usize> {
    if tied.is_empty() && objects.is_empty() {
        return Ok(0);
    }
    let catalog = doc.object(doc.catalog_id())?;
    let root = resolved(
        doc,
        catalog
            .as_ref()
            .and_then(|c| c.as_dict()?.get(b"StructTreeRoot")),
    )?;
    let tree = resolved(
        doc,
        root.as_ref().and_then(|r| r.as_dict()?.get(b"ParentTree")),
    )?;
    let Some(Object::Dict(tree)) = tree else {
        return Ok(0);
    };
    let mut elements = Vec::new();
    for (source, mcid) in tied {
        let holder = match source {
            Source::Page => page,
            Source::Draw(draw) => plan.draws[*draw].form,
        };
        let key = match doc.object(holder)? {
            Some(Object::Dict(dict)) => dict.get(b"StructParents").and_then(Object::as_i64),
            Some(Object::Stream(stream)) => {
                stream.dict.get(b"StructParents").and_then(Object::as_i64)
            }
            _ => None,
        };
        let Some(key) = key else {
            continue;
        };
        let items = number_tree_get(doc, &tree, key)?;
        let Some(Object::Array(items)) = resolved(doc, items.as_ref())? else {
            continue;
        };
        if let Some(Object::Ref(element)) = usize::try_from(*mcid).ok().and_then(|i| items.get(i)) {
            elements.push(*element);
        }
    }
    for key in objects {
        if let Some(Object::Ref(element)) = number_tree_get(doc, &tree, *key)? {
            elements.push(element);
        }
    }
    let mut seen = HashSet::new();
    let mut count = 0;
    for element in elements {
        let mut next = Some(element);
        for _ in 0..MAX_ANCESTORS {
            let Some(id) = next.filter(|id| seen.insert(*id)) else {
                break;
            };
            let Some(Object::Dict(mut dict)) = doc.object(id)? else {
                break;
            };
            if dict.get(b"Type").and_then(Object::as_name) == Some(b"StructTreeRoot") {
                break;
            }
            next = dict.get(b"P").and_then(Object::as_ref_id);
            if strip(&mut dict) {
                doc.set_object(id, Object::Dict(dict));
                count += 1;
            }
        }
    }
    Ok(count)
}

/// The value of `key` in the number tree `root`.
fn number_tree_get(doc: &Document, root: &Dict, key: i64) -> sealwax_core::Result<Option<Object>> {
    let mut stack = vec![(root.clone(), 0)];
    let mut read = 0;
    while let Some((node, depth)) = stack.pop() {
        if let Some(Object::Array(nums)) = resolved(doc, node.get(b"Nums"))?
            && let Some(pair) = nums
                .as_chunks::<2>()
                .0
                .iter()
                .find(|[k, _]| k.as_i64() == Some(key))
        {
            return Ok(Some(pair[1].clone()));
        }
        if depth >= MAX_TREE_DEPTH {
            continue;
        }
        let Some(Object::Array(kids)) = resolved(doc, node.get(b"Kids"))? else {
            continue;
        };
        for kid in kids.iter().rev() {
            read += 1;
            if read > MAX_TREE_NODES {
                return Ok(None);
            }
            let Some(Object::Dict(kid)) = resolved(doc, Some(kid))? else {
                continue;
            };
            let within = match resolved(doc, kid.get(b"Limits"))? {
                Some(Object::Array(limits)) => match limits.as_slice() {
                    [low, high] => match (low.as_i64(), high.as_i64()) {
                        (Some(low), Some(high)) => low <= key && key <= high,
                        _ => true,
                    },
                    _ => true,
                },
                _ => true,
            };
            if within {
                stack.push((kid, depth + 1));
            }
        }
    }
    Ok(None)
}

/// The content whose resources `source` reads: itself, or what draws it when it has none.
fn resources_source(plan: &Plan, mut source: Source) -> Source {
    while let Source::Draw(draw) = source {
        if plan.draws[draw].own_resources {
            break;
        }
        source = plan.draws[draw].parent;
    }
    source
}

/// The resources a page inherits from its parents.
fn inherited_resources(doc: &Document, page: &Dict) -> sealwax_core::Result<Option<Object>> {
    let mut parent = page.get(b"Parent").and_then(Object::as_ref_id);
    let mut seen = HashSet::new();
    while let Some(id) = parent {
        if !seen.insert(id) {
            break;
        }
        let Some(Object::Dict(node)) = doc.object(id)? else {
            break;
        };
        if let Some(resources) = node.get(b"Resources") {
            return Ok(Some(resources.clone()));
        }
        parent = node.get(b"Parent").and_then(Object::as_ref_id);
    }
    Ok(None)
}
