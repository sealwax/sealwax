//! The walk that adds up what drawing a page costs, and bounds what it would build.

use std::collections::{HashMap, HashSet};

use hayro_syntax::content::{Instruction, UntypedIter};
use hayro_syntax::object::{Array, Dict, Object, ObjectIdentifier, Stream};
use hayro_syntax::page::{Page, Resources};

use super::drawn::Unread;
use super::fonts::state_font;
use super::named::Kind;
use super::operands::{any_name, first_of_two, last_name};
use super::text::States;
use super::work::as_u64;
use super::{Limits, Peaks, end_in, exceeded, inline_images};
use crate::error::Result;

/// How many operators pass between two looks at the clock.
const TICKS_PER_CLOCK: u32 = 4096;
/// How deep forms, tiling patterns and glyph procedures may draw one another: reading them nests
/// as deep, and the stack it takes is not bounded otherwise.
const MAX_NESTED: usize = 100;
/// The most looking for the images written in all contents may cost when only
/// [`Walker::recording`]: a few seconds.
const MAX_SEARCHED: u64 = 1 << 30;

/// Where a form or a font is, with the resources it inherits where it is drawn, and the Type 3 font
/// set there.
pub(super) type CostKey = (usize, Option<[usize; 7]>, Option<usize>);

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
    costs: HashMap<CostKey, u64>,
    /// Those being walked: one drawn again before its walk is done draws itself.
    open: HashSet<ObjectIdentifier>,
    /// What drawing one glyph of each font checked costs: its glyph procedures' for a Type 3
    /// font, none for another.
    pub(super) fonts: HashMap<CostKey, u64>,
    /// The bytes each stream decoded to, once counted: what a stream decodes to depends on it
    /// alone, so a document keeps these from one page to the next (a font program used on
    /// every page is decoded once).
    pub(crate) streams: HashMap<ObjectIdentifier, u64>,
    /// The forms, images and patterns the pages draw, when asked for ([`Walker::recording`]).
    pub(super) drawn: Option<HashSet<ObjectIdentifier>>,
    pub(super) unread: Unread<'a>,
    /// The bytes read to check the streams an array (`true`) or a dictionary leads to, by where it
    /// is ([`Walker::streams_in`]).
    pub(super) led: HashMap<(bool, usize), u64>,
    /// What looking for the images written in the contents cost.
    searched: u64,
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
            led: HashMap::new(),
            searched: 0,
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
                self.content(data, page.resources(), None)?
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
                let read = self.read(annotation.data().len())?;
                let drawn = match annotation.get::<Object<'a>>(b"AP") {
                    Some(Object::Dict(appearances)) => {
                        self.appearances(&appearances, b"N", page.resources())?
                    }
                    _ => 0,
                };
                self.record_other_appearances(&annotation, page.resources())?;
                cost = self.add(cost, drawn.saturating_add(read).saturating_add(1))?;
            }
        }
        self.record_pending()?;
        self.peaks.page_cost = self.peaks.page_cost.max(cost);
        Ok(cost)
    }

    pub(super) fn tick(&mut self) -> Result<()> {
        self.ticks(1)
    }

    /// Let time pass, as much as `ticks` operators take.
    pub(super) fn ticks(&mut self, ticks: u32) -> Result<()> {
        self.ticks = self.ticks.saturating_add(ticks);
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
    /// is drawn. One without resources has those of its page, `resources`.
    pub(super) fn appearances(
        &mut self,
        appearances: &Dict<'a>,
        kind: &[u8],
        resources: &Resources<'a>,
    ) -> Result<u64> {
        match appearances.get::<Object<'a>>(kind) {
            Some(Object::Stream(stream)) => self.form(&stream, resources, None),
            Some(Object::Dict(states)) => {
                let mut most = 0;
                for key in states.keys() {
                    if let Some(stream) = states.get::<Stream<'a>>(key.as_ref()) {
                        most = most.max(self.form(&stream, resources, None)?);
                    }
                }
                Ok(most)
            }
            _ => Ok(0),
        }
    }

    /// What drawing `data` with `resources` costs, within the limits.
    pub(crate) fn content_of(&mut self, data: &[u8], resources: &Resources<'a>) -> Result<u64> {
        self.content(data, resources, None)
    }

    /// As [`Walker::content_of`], while the Type 3 font `font` is set.
    fn content(
        &mut self,
        data: &[u8],
        resources: &Resources<'a>,
        font: Option<&Dict<'a>>,
    ) -> Result<u64> {
        let searched = self.images_in(data)?;
        let mut cost = self.add(0, reading(as_u64(data.len()).saturating_add(searched)))?;
        let mut operators: u64 = 0;
        let mut states = States::new(font);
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
            let more = self.operator(&instruction, resources, &mut states)?;
            cost = self.add(cost, more.saturating_add(1))?;
        }
        self.record_unread(&data[read..], resources)?;
        Ok(cost)
    }

    /// What looking for the end of the images written in `data` costs hayro. Nothing else bounds
    /// it for all the contents of a document whose pages are only recorded.
    fn images_in(&mut self, data: &[u8]) -> Result<u64> {
        let cost = inline_images::check(data, &self.limits)?;
        self.searched = self.searched.saturating_add(cost);
        if self.drawn.is_some() && self.searched > MAX_SEARCHED {
            return Err(exceeded("inline images"));
        }
        Ok(cost)
    }

    /// What `instruction` costs past itself.
    fn operator(
        &mut self,
        instruction: &Instruction<'_, '_>,
        resources: &Resources<'a>,
        states: &mut States<'a>,
    ) -> Result<u64> {
        let (kind, name) = match &**instruction.operator {
            b"Tj" | b"'" | b"\"" | b"TJ" => return self.shown(instruction, resources, states),
            b"q" => {
                if !states.save() && self.drawn.is_none() {
                    return Err(exceeded("saved states"));
                }
                return Ok(0);
            }
            b"Q" => {
                states.restore();
                return Ok(0);
            }
            b"d" => {
                if let Some(Object::Array(dashes)) = first_of_two(instruction) {
                    self.dashes(dashes)?;
                }
                return Ok(0);
            }
            b"BI" => return self.written_images(instruction, resources),
            b"Tf" => match first_of_two(instruction) {
                Some(Object::Name(name)) => (Kind::Font, Some(name.clone())),
                _ => (Kind::Font, None),
            },
            b"Do" => (Kind::XObject, last_name(instruction)),
            b"sh" => (Kind::Shading, last_name(instruction)),
            b"scn" | b"SCN" => (Kind::Pattern, any_name(instruction)),
            b"cs" | b"CS" => (Kind::Space, last_name(instruction)),
            b"gs" => (Kind::State, last_name(instruction)),
            _ => return Ok(0),
        };
        let known = &mut states.known;
        let (named, read) = self.named_again(kind, name.as_ref(), resources, known)?;
        self.use_named(kind, named, resources, states)
            .map(|more| more.saturating_add(read))
    }

    /// What an operator that uses `named` costs past reading it.
    fn use_named(
        &mut self,
        kind: Kind,
        named: Option<Object<'a>>,
        resources: &Resources<'a>,
        states: &mut States<'a>,
    ) -> Result<u64> {
        Ok(match (kind, named) {
            (Kind::Font, font) => {
                let font = font.and_then(Object::into_dict);
                self.set_font(font, resources, states)?;
                0
            }
            (Kind::XObject, Some(Object::Stream(xobject))) => {
                self.xobject(&xobject, resources, states.font().as_ref())?
            }
            (Kind::Shading, Some(shading)) => self.shading(&shading)?,
            (Kind::Pattern, Some(pattern)) => self.pattern(&pattern, resources)?,
            (Kind::Space, Some(space)) => {
                // hayro keeps what it makes of it.
                self.streams_in(space)?;
                0
            }
            (Kind::State, Some(Object::Dict(state))) => {
                if let Some(font) = state_font(&state) {
                    self.set_font(Some(font), resources, states)?;
                }
                self.graphics_state(&state, resources)?
            }
            _ => 0,
        })
    }

    /// A form, a tiling pattern or an appearance: content drawn with its own resources, or with
    /// `inherited`, those of what draws it, when it has none; for a form, while the Type 3 font
    /// `font` is set.
    pub(super) fn form(
        &mut self,
        stream: &Stream<'a>,
        inherited: &Resources<'a>,
        font: Option<&Dict<'a>>,
    ) -> Result<u64> {
        self.record(stream);
        let own = stream.dict().get::<Dict<'a>>(b"Resources");
        let key = (
            start_of(stream.dict().data()),
            own.is_none().then(|| resource_key(inherited)),
            font.map(|font| start_of(font.data())),
        );
        if let Some(cost) = self.costs.get(&key).copied() {
            self.record_needs(&key, inherited)?;
            return Ok(cost);
        }
        if self.open.len() >= MAX_NESTED {
            return Err(exceeded("forms in forms"));
        }
        let id = stream.dict().obj_id();
        if let Some(id) = id
            && !self.open.insert(id)
        {
            // It is recorded already, and nothing is drawn from what is recorded.
            return match self.drawn {
                Some(_) => Ok(0),
                None => Err(exceeded("forms drawing themselves")),
            };
        }
        self.start_needs();
        let own = own.map(Resources::new);
        let cost = self.form_content(stream, own.as_ref().unwrap_or(inherited), font)?;
        if let Some(id) = id {
            self.open.remove(&id);
        }
        self.costs.insert(key, cost);
        self.end_needs(key);
        self.record_needs(&key, inherited)?;
        Ok(cost)
    }

    fn form_content(
        &mut self,
        stream: &Stream<'a>,
        resources: &Resources<'a>,
        font: Option<&Dict<'a>>,
    ) -> Result<u64> {
        if let Some(group) = stream.dict().get::<Dict<'a>>(b"Group") {
            self.streams_under(&group, &[b"CS"])?;
        }
        self.stream(stream, self.limits.max_stream_bytes)?;
        // What does not decode, the interpreter does not draw either.
        let cost = if let Ok(data) = stream.decoded_data() {
            self.peaks.stream_bytes = self.peaks.stream_bytes.max(as_u64(data.len()));
            self.content(&data, resources, font)?
        } else {
            self.record_all(resources)?;
            0
        };
        self.add(cost, reading(as_u64(stream.raw_data().len())))
    }
}

/// What reading `bytes` costs, next to drawing: what is drawn is read again each time.
pub(super) fn reading(bytes: u64) -> u64 {
    bytes / 64
}
