//! The walk that adds up what drawing a page costs, and bounds what it would build.

use std::collections::{HashMap, HashSet};

use hayro_syntax::content::{Instruction, UntypedIter};
use hayro_syntax::object::{Array, Dict, Name, Object, ObjectIdentifier, Stream};
use hayro_syntax::page::{Page, Resources};

use super::streams::{most_bytes, side};
use super::{Limits, Peaks, end_in, exceeded, inline_images};
use crate::error::Result;

/// How many operators pass between two looks at the clock.
const TICKS_PER_CLOCK: u32 = 4096;
/// How deep forms, tiling patterns and glyph procedures may draw one another: reading them nests
/// as deep, and the stack it takes is not bounded otherwise.
const MAX_NESTED: usize = 100;

// Resource dictionaries borrow immutable input bytes throughout one walk. Distinguish the
// dictionaries a form or Type 3 glyph procedure inherits at different drawing sites.
type CostKey = (ObjectIdentifier, Option<[usize; 7]>);

fn resource_key(resources: &Resources<'_>) -> [usize; 7] {
    [
        &resources.fonts,
        &resources.x_objects,
        &resources.ext_g_states,
        &resources.patterns,
        &resources.shadings,
        &resources.properties,
        &resources.color_spaces,
    ]
    .map(|d| d.data().as_ptr() as usize)
}

/// Walks what drawing pages reads, each stream once, and adds up what drawing them costs.
pub(crate) struct Walker<'a> {
    pub(super) limits: Limits,
    /// What drawing each form, tiling pattern or appearance costs, once known.
    costs: HashMap<CostKey, u64>,
    /// Those being walked: one drawn again before its walk is done draws itself.
    open: HashSet<ObjectIdentifier>,
    /// What drawing one glyph of each font checked costs: its glyph procedures' for a Type 3
    /// font, none for another.
    fonts: HashMap<CostKey, u64>,
    /// The bytes each stream decoded to, once counted: what a stream decodes to depends on it
    /// alone, so a document keeps these from one page to the next (a font program used on
    /// every page is decoded once).
    pub(crate) streams: HashMap<ObjectIdentifier, u64>,
    /// The forms, images and patterns the pages draw, when asked for ([`Walker::recording`]).
    pub(super) drawn: Option<HashSet<ObjectIdentifier>>,
    /// The dictionaries [`Walker::streams_in`] went through.
    inspected: HashSet<ObjectIdentifier>,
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
        self.peaks.page_cost = self.peaks.page_cost.max(cost);
        Ok(cost)
    }

    /// Check that the streams of a page's content, which hayro joins, decode to at most
    /// [`Limits::max_stream_bytes`] together: one can be named any number of times.
    fn contents(&mut self, parts: &Array<'a>) -> Result<()> {
        let bound = self.limits.max_stream_bytes;
        let mut most: u64 = 0;
        for part in parts.filter_iter::<Stream<'a>>() {
            self.tick()?;
            // A blank comes after each.
            most = most.saturating_add(most_bytes(&part)).saturating_add(1);
        }
        if most <= bound {
            return Ok(());
        }
        let mut total: u64 = 0;
        for part in parts.filter_iter::<Stream<'a>>() {
            self.tick()?;
            let id = part.dict().obj_id();
            let counted = match id.and_then(|id| self.streams.get(&id)) {
                Some(counted) => *counted,
                None => self.limits.count(&part, bound - total)?,
            };
            if let Some(id) = id {
                self.streams.insert(id, counted);
            }
            total = total.saturating_add(counted).saturating_add(1);
            if total > bound {
                return Err(exceeded("max_stream_bytes"));
            }
        }
        self.peaks.stream_bytes = self.peaks.stream_bytes.max(total);
        Ok(())
    }

    /// Check the streams `object` leads to: the profile or the palette of a colour space, the
    /// functions of a shading.
    fn streams_in(&mut self, object: Object<'a>) -> Result<()> {
        let mut pending = vec![object];
        while let Some(object) = pending.pop() {
            self.tick()?;
            let dict = match object {
                Object::Array(items) => {
                    pending.extend(items.filter_iter::<Object<'a>>());
                    continue;
                }
                Object::Stream(stream) => {
                    self.stream(&stream, self.limits.max_stream_bytes)?;
                    stream.dict().clone()
                }
                Object::Dict(dict) => dict,
                _ => continue,
            };
            if dict.obj_id().is_none_or(|id| self.inspected.insert(id)) {
                pending.extend(dict.keys().filter_map(|key| dict.get::<Object<'a>>(&*key)));
            }
        }
        Ok(())
    }

    /// Check the streams entries `keys` of `dict` lead to.
    fn streams_under(&mut self, dict: &Dict<'a>, keys: &[&[u8]]) -> Result<()> {
        for key in keys {
            if let Some(object) = dict.get::<Object<'a>>(key) {
                self.streams_in(object)?;
            }
        }
        Ok(())
    }

    /// Check the streams of the colour space `resources` call `name`.
    fn named_space(&mut self, name: Option<&[u8]>, resources: &Resources<'a>) -> Result<()> {
        match name.and_then(|name| resources.color_spaces.get::<Object<'a>>(name)) {
            Some(space) => self.streams_in(space),
            None => Ok(()),
        }
    }

    /// Check that `stream` decodes to at most `at_most` bytes before anything decodes it.
    fn stream(&mut self, stream: &Stream<'_>, at_most: u64) -> Result<()> {
        // An image in the content has no number: it is counted each time.
        let id = stream.dict().obj_id();
        let counted = match id.and_then(|id| self.streams.get(&id)) {
            Some(&counted) if counted <= at_most => Some(counted),
            _ => self.limits.check_stream_within(stream, at_most)?,
        };
        if let Some(counted) = counted {
            self.peaks.stream_bytes = self.peaks.stream_bytes.max(counted);
            if let Some(id) = id {
                self.streams.insert(id, counted);
            }
        }
        Ok(())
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
        inline_images::check(data)?;
        let mut cost = 0;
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
    fn form(&mut self, stream: &Stream<'a>, inherited: Option<&Resources<'a>>) -> Result<u64> {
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

    /// What drawing one glyph of the font graphics state `state` sets costs past the glyph
    /// itself, if it sets one.
    fn state_font(&mut self, state: &Dict<'a>, resources: &Resources<'a>) -> Result<Option<u64>> {
        let set = state.get::<Array<'a>>(b"Font");
        match set.and_then(|set| set.iter::<Object<'a>>().next()) {
            Some(Object::Dict(font)) => self.font(&font, resources).map(Some),
            _ => Ok(None),
        }
    }

    fn graphics_state(&mut self, state: &Dict<'a>, resources: &Resources<'a>) -> Result<u64> {
        let dashes = state.get::<Array<'a>>(b"D");
        if let Some(Object::Array(dashes)) = dashes.and_then(|d| d.iter::<Object<'a>>().next()) {
            self.dashes(&dashes)?;
        }
        let Some(mask) = state.get::<Dict<'a>>(b"SMask") else {
            return Ok(0);
        };
        self.streams_under(&mask, &[b"TR"])?;
        match mask.get::<Stream<'a>>(b"G") {
            Some(group) => self.form(&group, Some(resources)),
            None => Ok(0),
        }
    }

    /// What drawing one glyph of `font` costs past the glyph itself, after checking what the
    /// interpreter would build from it.
    fn font(&mut self, font: &Dict<'a>, resources: &Resources<'a>) -> Result<u64> {
        let id = font.obj_id();
        let subtype = font.get::<Name<'a>>(b"Subtype");
        let inherits =
            subtype.as_deref() == Some(b"Type3") && font.get::<Dict<'a>>(b"Resources").is_none();
        let key = id.map(|id| (id, inherits.then(|| resource_key(resources))));
        if let Some(cost) = key.and_then(|key| self.fonts.get(&key)) {
            return Ok(*cost);
        }
        let bound = self.limits.max_stream_bytes;
        for key in [&b"ToUnicode"[..], b"Encoding"] {
            if let Some(cmap) = font.get::<Stream<'a>>(key) {
                self.stream(&cmap, bound)?;
            }
        }
        let descendant = font
            .get::<Array<'a>>(b"DescendantFonts")
            .and_then(|fonts| fonts.iter::<Dict<'a>>().next());
        let described = descendant.as_ref().unwrap_or(font);
        if let Some(descriptor) = described.get::<Dict<'a>>(b"FontDescriptor") {
            for key in [&b"FontFile"[..], b"FontFile2", b"FontFile3"] {
                if let Some(program) = descriptor.get::<Stream<'a>>(key) {
                    self.stream(&program, bound)?;
                }
            }
        }
        let cost = match subtype.as_deref() {
            Some(b"Type0") => {
                if let Some(descendant) = &descendant {
                    for (key, values) in [(&b"W"[..], 1), (b"W2", 3)] {
                        if let Some(widths) = descendant.get::<Array<'a>>(key) {
                            self.widths(&widths, values)?;
                        }
                    }
                }
                0
            }
            Some(b"Type3") => {
                let own = font.get::<Dict<'a>>(b"Resources").map(Resources::new);
                let mut most = 0;
                if let Some(procedures) = font.get::<Dict<'a>>(b"CharProcs") {
                    for key in procedures.keys() {
                        self.tick()?;
                        if let Some(procedure) = procedures.get::<Stream<'a>>(key.as_ref()) {
                            most = most.max(
                                self.form(&procedure, Some(own.as_ref().unwrap_or(resources)))?,
                            );
                        }
                    }
                }
                most
            }
            _ => 0,
        };
        if let Some(key) = key {
            self.fonts.insert(key, cost);
        }
        Ok(cost)
    }

    /// A CID font's `/W` or `/W2`: `c [...]` entries, or `first last` ranges followed by
    /// `values` numbers (one for `/W`, three for `/W2`).
    fn widths(&mut self, widths: &Array<'a>, values: usize) -> Result<()> {
        let entries: Vec<Object<'a>> = widths.iter::<Object<'a>>().collect();
        let mut at = 0;
        while at < entries.len() {
            self.tick()?;
            match (entries.get(at), entries.get(at + 1)) {
                (Some(Object::Number(_)), Some(Object::Array(_))) => at += 2,
                (Some(Object::Number(first)), Some(Object::Number(last))) => {
                    let span = last.as_f64() - first.as_f64();
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    let whole = span.clamp(0.0, u64::MAX as f64) as u64;
                    self.peaks.code_range = self.peaks.code_range.max(whole);
                    #[allow(clippy::cast_precision_loss)]
                    if !span.is_finite() || span >= self.limits.max_code_range as f64 {
                        return Err(exceeded("max_code_range"));
                    }
                    at += 2 + values;
                }
                _ => at += 1,
            }
        }
        Ok(())
    }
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
