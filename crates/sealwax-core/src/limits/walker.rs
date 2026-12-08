//! The walk that adds up what drawing a page costs, and bounds what it would build.

use std::collections::{HashMap, HashSet};

use hayro_syntax::content::{Instruction, UntypedIter};
use hayro_syntax::object::{Array, Dict, Name, Object, ObjectIdentifier, Stream};
use hayro_syntax::page::{Page, Resources};

use super::drawn::Unread;
use super::streams::side;
use super::work::as_u64;
use super::{Limits, Peaks, end_in, exceeded, inline_images};
use crate::error::Result;

/// How many operators pass between two looks at the clock.
const TICKS_PER_CLOCK: u32 = 4096;
/// How deep forms, tiling patterns and glyph procedures may draw one another: reading them nests
/// as deep, and the stack it takes is not bounded otherwise.
const MAX_NESTED: usize = 100;

/// A form or a font, and the resources it inherits where it is drawn.
pub(super) type CostKey<T> = (T, Option<[usize; 7]>);

/// Where `data`, a part of the document, is: what tells an object written in another one apart,
/// which has the number of the one around it. The document does not move throughout one walk.
pub(super) fn start_of(data: &[u8]) -> usize {
    data.as_ptr().addr()
}

pub(super) fn resource_key(resources: &Resources<'_>) -> [usize; 7] {
    [
        &resources.fonts,
        &resources.x_objects,
        &resources.ext_g_states,
        &resources.patterns,
        &resources.shadings,
        &resources.properties,
        &resources.color_spaces,
    ]
    .map(|d| start_of(d.data()))
}

/// Walks what drawing pages reads, each stream once, and adds up what drawing them costs.
pub(crate) struct Walker<'a> {
    pub(super) limits: Limits,
    /// What drawing each form, tiling pattern or appearance costs, once known.
    costs: HashMap<CostKey<ObjectIdentifier>, u64>,
    /// Those being walked: one drawn again before its walk is done draws itself.
    open: HashSet<ObjectIdentifier>,
    /// What drawing one glyph of each font checked costs: its glyph procedures' for a Type 3
    /// font, none for another.
    pub(super) fonts: HashMap<CostKey<usize>, u64>,
    /// The bytes each stream decoded to, once counted: what a stream decodes to depends on it
    /// alone, so a document keeps these from one page to the next (a font program used on
    /// every page is decoded once).
    pub(crate) streams: HashMap<ObjectIdentifier, u64>,
    /// The forms, images and patterns the pages draw, when asked for ([`Walker::recording`]).
    pub(super) drawn: Option<HashSet<ObjectIdentifier>>,
    pub(super) unread: Unread<'a>,
    /// The dictionaries (`true`) and arrays [`Walker::streams_in`] went through.
    pub(super) inspected: HashSet<(bool, usize)>,
    ticks: u32,
    pub(crate) peaks: Peaks,
    _pages: std::marker::PhantomData<Page<'a>>,
}

impl<'a> Walker<'a> {
    pub(crate) fn new(limits: Limits) -> Self {
        Self {
            limits,
            costs: HashMap::new(),
            open: HashSet::new(),
            fonts: HashMap::new(),
            streams: HashMap::new(),
            drawn: None,
            unread: Unread::default(),
            inspected: HashSet::new(),
            ticks: 0,
            peaks: Peaks::default(),
            _pages: std::marker::PhantomData,
        }
    }

    /// What drawing `page` costs, its annotations' appearances included.
    pub(crate) fn page(&mut self, page: &Page<'a>) -> Result<u64> {
        let bound = self.limits.max_stream_bytes;
        match page.raw().get::<Object<'a>>(b"Contents") {
            Some(Object::Stream(contents)) => self.stream(&contents, bound)?,
            Some(Object::Array(parts)) => self.contents(&parts)?,
            _ => {}
        }
        let mut cost = match page.page_stream() {
            Some(data) => {
                let bytes = u64::try_from(data.len()).unwrap_or(u64::MAX);
                self.peaks.stream_bytes = self.peaks.stream_bytes.max(bytes);
                self.content(data, page.resources())?
            }
            None => 0,
        };
        self.record_unreadable(page)?;
        if let Some(annotations) = page.raw().get::<Array<'a>>(b"Annots") {
            let count = u64::try_from(annotations.raw_iter().count()).unwrap_or(u64::MAX);
            self.peaks.annotations = self.peaks.annotations.max(count);
            if count > self.limits.max_annotations {
                return Err(exceeded("max_annotations"));
            }
            for annotation in annotations.filter_iter::<Dict<'a>>() {
                self.tick()?;
                let drawn = match annotation.get::<Object<'a>>(b"AP") {
                    Some(Object::Dict(appearances)) => self.appearances(&appearances, b"N")?,
                    _ => 0,
                };
                self.record_other_appearances(&annotation)?;
                cost = self.add(cost, drawn.saturating_add(1))?;
            }
        }
        self.record_pending()?;
        self.peaks.page_cost = self.peaks.page_cost.max(cost);
        Ok(cost)
    }

    pub(super) fn tick(&mut self) -> Result<()> {
        self.ticks += 1;
        if self.ticks >= TICKS_PER_CLOCK {
            self.ticks = 0;
            self.limits.check_time()?;
        }
        Ok(())
    }

    fn add(&self, cost: u64, more: u64) -> Result<u64> {
        let total = cost.saturating_add(more);
        if total > self.limits.max_page_cost {
            return Err(exceeded("max_page_cost"));
        }
        Ok(total)
    }

    /// Appearance `kind` (`/N`, the normal one): a stream, or one stream per state, of which one
    /// is drawn.
    pub(super) fn appearances(&mut self, appearances: &Dict<'a>, kind: &[u8]) -> Result<u64> {
        match appearances.get::<Object<'a>>(kind) {
            Some(Object::Stream(stream)) => self.form(&stream, None),
            Some(Object::Dict(states)) => {
                let mut most = 0;
                for key in states.keys() {
                    if let Some(stream) = states.get::<Stream<'a>>(key.as_ref()) {
                        most = most.max(self.form(&stream, None)?);
                    }
                }
                Ok(most)
            }
            _ => Ok(0),
        }
    }

    /// What drawing `data` with `resources` costs, within the limits.
    pub(crate) fn content_of(&mut self, data: &[u8], resources: &Resources<'a>) -> Result<u64> {
        self.content(data, resources)
    }

    #[expect(clippy::too_many_lines)]
    fn content(&mut self, data: &[u8], resources: &Resources<'a>) -> Result<u64> {
        let searched = inline_images::check(data)?;
        let mut cost = self.add(0, reading(as_u64(data.len()).saturating_add(searched)))?;
        let mut operators: u64 = 0;
        // What a glyph of the current font costs past its own (a Type 3 glyph is drawn by a
        // content stream). Kept until the next `Tf`, past a `Q` that would restore an earlier
        // font: an over-estimate, never an under-estimate.
        let mut glyph: u64 = 0;
        let mut iter = UntypedIter::new(data);
        let mut read = 0;
        while let Some(instruction) = iter.next() {
            read = end_in(data, instruction.operator).unwrap_or(read);
            operators += 1;
            self.peaks.operators = self.peaks.operators.max(operators);
            if operators > self.limits.max_operators {
                return Err(exceeded("max_operators"));
            }
            self.tick()?;
            let more = match &**instruction.operator {
                b"Tj" | b"'" | b"\"" | b"TJ" => {
                    let shown = shown_bytes(&instruction);
                    self.peaks.shown_bytes = self.peaks.shown_bytes.max(shown);
                    if shown > self.limits.max_shown_bytes {
                        return Err(exceeded("max_shown_bytes"));
                    }
                    shown.saturating_mul(glyph.saturating_add(1))
                }
                b"Tf" => {
                    let font = match first_of_two(&instruction) {
                        Some(Object::Name(name)) => resources.fonts.get::<Dict<'a>>(name),
                        _ => None,
                    };
                    glyph = match font {
                        Some(font) => self.font(&font, resources)?,
                        None => 0,
                    };
                    0
                }
                b"Do" => match last_name(&instruction)
                    .and_then(|n| resources.x_objects.get::<Stream<'a>>(&*n))
                {
                    Some(xobject) => self.xobject(&xobject, resources)?,
                    None => 0,
                },
                b"sh" => match last_name(&instruction)
                    .and_then(|n| resources.shadings.get::<Object<'a>>(&*n))
                {
                    Some(shading) => self.shading(&shading)?,
                    None => 0,
                },
                b"scn" | b"SCN" => match any_name(&instruction)
                    .and_then(|n| resources.patterns.get::<Object<'a>>(&*n))
                {
                    Some(pattern) => self.pattern(&pattern, resources)?,
                    None => 0,
                },
                b"cs" | b"CS" => {
                    self.named_space(last_name(&instruction).as_deref(), resources)?;
                    0
                }
                b"gs" => match last_name(&instruction)
                    .and_then(|n| resources.ext_g_states.get::<Dict<'a>>(&*n))
                {
                    Some(state) => {
                        if let Some(set) = self.state_font(&state, resources)? {
                            glyph = set;
                        }
                        self.graphics_state(&state, resources)?
                    }
                    None => 0,
                },
                b"d" => {
                    if let Some(Object::Array(dashes)) = first_of_two(&instruction) {
                        self.dashes(dashes)?;
                    }
                    0
                }
                b"BI" => {
                    for operand in instruction.operands() {
                        if let Object::Stream(image) = operand {
                            self.image(image)?;
                            let space = image.dict().get::<Name<'_>>(b"CS");
                            let space = space.or_else(|| image.dict().get(b"ColorSpace"));
                            self.named_space(space.as_deref(), resources)?;
                        }
                    }
                    0
                }
                _ => 0,
            };
            cost = self.add(cost, more.saturating_add(1))?;
        }
        self.record_unread(&data[read..], resources)?;
        Ok(cost)
    }

    /// Check the period of a dash pattern.
    fn dashes(&mut self, dashes: &Array<'_>) -> Result<()> {
        let period: f64 = dashes
            .iter::<f64>()
            .filter(|v| v.is_finite())
            .map(f64::abs)
            .sum();
        if period > 0.0 {
            let shortest = self.peaks.dash_period.map_or(period, |p| p.min(period));
            self.peaks.dash_period = Some(shortest);
            if period < self.limits.min_dash_period {
                return Err(exceeded("min_dash_period"));
            }
        }
        Ok(())
    }

    pub(super) fn xobject(
        &mut self,
        xobject: &Stream<'a>,
        resources: &Resources<'a>,
    ) -> Result<u64> {
        match xobject.dict().get::<Name<'a>>(b"Subtype").as_deref() {
            Some(b"Image") => {
                self.image(xobject)?;
                let spaces: [&[u8]; 2] = [b"CS", b"ColorSpace"];
                self.streams_under(xobject.dict(), &spaces)?;
                for key in spaces {
                    let space = xobject.dict().get::<Name<'a>>(key);
                    self.named_space(space.as_deref(), resources)?;
                }
                for key in [&b"SMask"[..], b"Mask"] {
                    if let Some(mask) = xobject.dict().get::<Stream<'a>>(key) {
                        self.image(&mask)?;
                        self.streams_under(mask.dict(), &spaces)?;
                    }
                }
                Ok(1)
            }
            Some(b"Form") => self.form(xobject, Some(resources)),
            _ => Ok(0),
        }
    }

    /// A form, a tiling pattern or an appearance: content drawn with its own resources, or with
    /// those of what draws it when it has none.
    pub(super) fn form(
        &mut self,
        stream: &Stream<'a>,
        inherited: Option<&Resources<'a>>,
    ) -> Result<u64> {
        self.record(stream);
        let id = stream.dict().obj_id();
        let own = stream.dict().get::<Dict<'a>>(b"Resources");
        let key = id.map(|id| (id, inherited.filter(|_| own.is_none()).map(resource_key)));
        if let Some(cost) = key.and_then(|key| self.costs.get(&key)) {
            return Ok(*cost);
        }
        if self.open.len() >= MAX_NESTED {
            return Err(exceeded("forms in forms"));
        }
        if let Some(id) = id
            && !self.open.insert(id)
        {
            // It is recorded already, and nothing is drawn from what is recorded.
            return match self.drawn {
                Some(_) => Ok(0),
                None => Err(exceeded("forms drawing themselves")),
            };
        }
        let own = own.map(Resources::new);
        let empty;
        let resources = match (&own, inherited) {
            (Some(own), _) => own,
            (None, Some(inherited)) => inherited,
            (None, None) => {
                empty = Resources::new(Dict::default());
                &empty
            }
        };
        if let Some(group) = stream.dict().get::<Dict<'a>>(b"Group") {
            self.streams_under(&group, &[b"CS"])?;
        }
        // What does not decode, the interpreter does not draw either.
        let cost = match self.stream(stream, self.limits.max_stream_bytes) {
            Err(error) => Err(error),
            Ok(()) => match stream.decoded_data() {
                Ok(data) => {
                    let bytes = u64::try_from(data.len()).unwrap_or(u64::MAX);
                    self.peaks.stream_bytes = self.peaks.stream_bytes.max(bytes);
                    self.content(&data, resources)
                }
                Err(_) => self.record_all(resources).map(|()| 0),
            },
        };
        let raw = as_u64(stream.raw_data().len());
        let cost = cost.and_then(|cost| self.add(cost, reading(raw)));
        if let Some(id) = id {
            self.open.remove(&id);
        }
        let cost = cost?;
        if let Some(key) = key {
            self.costs.insert(key, cost);
        }
        Ok(cost)
    }

    /// An image: its pixels, then what its data decodes to, up to eight bytes a pixel.
    fn image(&mut self, image: &Stream<'_>) -> Result<()> {
        self.record(image);
        let dict = image.dict();
        let width = side(dict, b"W", b"Width").unwrap_or(0);
        let height = side(dict, b"H", b"Height").unwrap_or(0);
        let pixels = u64::from(width) * u64::from(height);
        self.peaks.image_pixels = self.peaks.image_pixels.max(pixels);
        if pixels > self.limits.max_image_pixels {
            return Err(exceeded("max_image_pixels"));
        }
        self.stream(
            image,
            self.limits.max_stream_bytes.max(pixels.saturating_mul(8)),
        )
    }

    fn shading(&mut self, shading: &Object<'a>) -> Result<u64> {
        let dict = match shading {
            Object::Dict(dict) => dict,
            Object::Stream(mesh) => mesh.dict(),
            _ => return Ok(1),
        };
        self.streams_under(dict, &[b"ColorSpace", b"CS", b"Function"])?;
        let Object::Stream(mesh) = shading else {
            return Ok(1);
        };
        self.stream(mesh, self.limits.max_stream_bytes)?;
        if let Ok(data) = mesh.decoded_data() {
            let bytes = u64::try_from(data.len()).unwrap_or(u64::MAX);
            self.peaks.mesh_bytes = self.peaks.mesh_bytes.max(bytes);
            if bytes > self.limits.max_mesh_bytes {
                return Err(exceeded("max_mesh_bytes"));
            }
        }
        Ok(1)
    }

    pub(super) fn pattern(
        &mut self,
        pattern: &Object<'a>,
        resources: &Resources<'a>,
    ) -> Result<u64> {
        match pattern {
            Object::Stream(tiling) => self.form(tiling, Some(resources)),
            Object::Dict(shading_pattern) => match shading_pattern.get::<Object<'a>>(b"Shading") {
                Some(shading) => self.shading(&shading),
                None => Ok(0),
            },
            _ => Ok(0),
        }
    }

    pub(super) fn graphics_state(
        &mut self,
        state: &Dict<'a>,
        resources: &Resources<'a>,
    ) -> Result<u64> {
        let dashes = state.get::<Array<'a>>(b"D");
        if let Some(Object::Array(dashes)) = dashes.and_then(|d| d.iter::<Object<'a>>().next()) {
            self.dashes(&dashes)?;
        }
        self.streams_under(state, &[b"TR", b"TR2"])?;
        let Some(mask) = state.get::<Dict<'a>>(b"SMask") else {
            return Ok(0);
        };
        self.streams_under(&mask, &[b"TR"])?;
        match mask.get::<Stream<'a>>(b"G") {
            Some(group) => self.form(&group, Some(resources)),
            None => Ok(0),
        }
    }
}

/// What reading `bytes` costs, next to drawing: what is drawn is read again each time.
fn reading(bytes: u64) -> u64 {
    bytes / 64
}

/// The last operand of `instruction`, when it is a name: the resource most operators use.
fn last_name<'a>(instruction: &Instruction<'_, 'a>) -> Option<Name<'a>> {
    match instruction.operands().last()? {
        Object::Name(name) => Some(name.clone()),
        _ => None,
    }
}

/// The last name among the operands of `instruction`: the pattern of `scn`, wherever it is.
fn any_name<'a>(instruction: &Instruction<'_, 'a>) -> Option<Name<'a>> {
    let names = instruction.operands().filter_map(|operand| match operand {
        Object::Name(name) => Some(name.clone()),
        _ => None,
    });
    names.last()
}

/// The first operand of an operator that takes two: hayro takes those next to the operator.
fn first_of_two<'b, 'a>(instruction: &Instruction<'b, 'a>) -> Option<&'b Object<'a>> {
    let before = instruction.operands().count().checked_sub(2)?;
    instruction.operands().nth(before)
}

/// The bytes the strings of a text-showing operator hold.
fn shown_bytes(instruction: &Instruction<'_, '_>) -> u64 {
    let mut shown: u64 = 0;
    for operand in instruction.operands() {
        match operand {
            Object::String(text) => {
                shown =
                    shown.saturating_add(u64::try_from(text.as_bytes().len()).unwrap_or(u64::MAX));
            }
            Object::Array(items) => {
                for item in items.iter::<Object<'_>>() {
                    if let Object::String(text) = item {
                        shown = shown.saturating_add(
                            u64::try_from(text.as_bytes().len()).unwrap_or(u64::MAX),
                        );
                    }
                }
            }
            _ => {}
        }
    }
    shown
}
