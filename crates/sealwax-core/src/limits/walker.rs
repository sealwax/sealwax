//! The walk that adds up what drawing a page costs, and bounds what it would build.

use std::collections::{HashMap, HashSet};

use hayro_syntax::content::{Instruction, UntypedIter};
use hayro_syntax::object::{Array, Dict, Object, ObjectIdentifier};
use hayro_syntax::page::{Page, Resources};

use super::drawn::{Drawn, Unread};
use super::fonts::state_font;
use super::named::Kind;
use super::operands::{any_name, first_of_two, font_name, last_name};
use super::reached::Led;
use super::text::{Frame, States, Text, Walked};
use super::work::as_u64;
use super::{Limits, Peaks, end_in, exceeded, inline_images};
use crate::error::Result;

/// How many operators pass between two looks at the clock.
const TICKS_PER_CLOCK: u32 = 4096;
/// The most looking for the images written in all contents may cost when only
/// [`Walker::recording`]: a few seconds. A photo written there costs a sixteenth of its bytes.
const MAX_SEARCHED: u64 = 1 << 30;

/// Where a form or a font is, with the resources it inherits where it is drawn, and the Type 3 font
/// set there when it shows text in it.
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
    pub(super) costs: HashMap<CostKey, Walked>,
    /// What reading the resources of each costs, for those that have their own.
    pub(super) own_resources: HashMap<usize, Option<u64>>,
    /// What drawing one of several appearances costs, by where they are.
    pub(super) choices: HashMap<(usize, [usize; 7]), Walked>,
    /// Those being walked: one drawn again before its walk is done draws itself.
    pub(super) open: HashSet<ObjectIdentifier>,
    /// What drawing one glyph of each font checked costs: its glyph procedures' for a Type 3
    /// font, none for another.
    pub(super) fonts: HashMap<CostKey, Walked>,
    /// The bytes each stream decoded to, once counted: what a stream decodes to depends on it
    /// alone, so a document keeps these from one page to the next (a font program used on
    /// every page is decoded once).
    pub(crate) streams: HashMap<ObjectIdentifier, u64>,
    /// What the pages draw, when asked for ([`Walker::recording`]).
    pub(super) drawn: Option<Drawn>,
    pub(super) unread: Unread<'a>,
    /// The bytes read to check the streams an array (`true`) or a dictionary leads to, by where it
    /// is ([`Walker::streams_in`]).
    pub(super) led: HashMap<(bool, usize), Led>,
    /// What starting to interpret costs, once known ([`Walker::know_start`]).
    pub(super) start: Option<u64>,
    /// What looking for the images written in the contents may still cost.
    searchable: u64,
    /// The bytes of contents, and of what they name, that may still be read to record what the
    /// pages draw.
    pub(super) readable: u64,
    pub(super) frame: Frame,
    ticks: u32,
    pub(crate) peaks: Peaks,
    _pages: std::marker::PhantomData<Page<'a>>,
}

impl<'a> Walker<'a> {
    pub(crate) fn new(limits: Limits) -> Self {
        Self {
            limits,
            costs: HashMap::new(),
            own_resources: HashMap::new(),
            choices: HashMap::new(),
            open: HashSet::new(),
            fonts: HashMap::new(),
            streams: HashMap::new(),
            drawn: None,
            unread: Unread::default(),
            led: HashMap::new(),
            start: None,
            searchable: MAX_SEARCHED,
            // Without recording, what is read counts for the cost of a page.
            readable: u64::MAX,
            frame: Frame::default(),
            ticks: 0,
            peaks: Peaks::default(),
            _pages: std::marker::PhantomData,
        }
    }

    /// What drawing `page` costs, its annotations' appearances included.
    pub(crate) fn page(&mut self, page: &Page<'a>) -> Result<u64> {
        let cost = self.whole(|walker| walker.page_and_annotations(page))?;
        self.peaks.page_cost = self.peaks.page_cost.max(cost);
        Ok(cost)
    }

    fn page_and_annotations(&mut self, page: &Page<'a>) -> Result<u64> {
        self.know_start(page)?;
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
                let drawn =
                    self.apart(|walker| walker.content(data, page.resources(), &Text::default()))?;
                self.draws(&drawn, &Text::default());
                drawn.cost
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
                        self.read(appearances.data().len())?;
                        self.appearances(&appearances, b"N", page.resources())?
                    }
                    _ => 0,
                };
                self.record_other_appearances(&annotation, page.resources())?;
                let read = read.saturating_add(self.start());
                cost = self.add(cost, drawn.saturating_add(read).saturating_add(1))?;
            }
        }
        self.record_pending()?;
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

    pub(super) fn add(&self, cost: u64, more: u64) -> Result<u64> {
        let total = cost.saturating_add(more);
        if total > self.limits.max_page_cost {
            return Err(exceeded("max_page_cost"));
        }
        Ok(total)
    }

    /// What drawing `data` with the resources of `page` costs, within the limits.
    pub(crate) fn content_on(&mut self, page: &Page<'a>, data: &[u8]) -> Result<u64> {
        self.know_start(page)?;
        self.whole(|walker| walker.content(data, page.resources(), &Text::default()))
    }

    /// What drawing `data` with `resources` costs, drawn while `text` is set.
    pub(super) fn content(
        &mut self,
        data: &[u8],
        resources: &Resources<'a>,
        text: &Text<'a>,
    ) -> Result<u64> {
        let searched = self.images_in(data)?;
        let mut cost = self.add(0, reading(as_u64(data.len()).saturating_add(searched)))?;
        let mut operators: u64 = 0;
        let mut states = States::new(text);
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
    /// it, or what is read, for all the contents of a document whose pages are only recorded.
    fn images_in(&mut self, data: &[u8]) -> Result<u64> {
        let cost = inline_images::check(data, &self.limits)?;
        if self.drawn.is_some() {
            let left = self.searchable.checked_sub(cost);
            self.searchable = left.ok_or(exceeded("inline images"))?;
            self.take_readable(data.len())?;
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
                self.save(states);
                return Ok(0);
            }
            b"Q" => {
                self.restore(states);
                return Ok(0);
            }
            b"d" => {
                if let Some(Object::Array(dashes)) = first_of_two(instruction) {
                    self.dashes(dashes)?;
                }
                return Ok(0);
            }
            b"BI" => return self.written_images(instruction, resources),
            b"Tf" => match font_name(instruction) {
                Some(name) => (Kind::Font, Some(name)),
                None => return Ok(0),
            },
            b"Do" => (Kind::XObject, last_name(instruction)),
            b"sh" => (Kind::Shading, last_name(instruction)),
            b"scn" | b"SCN" => (Kind::Pattern, any_name(instruction)),
            b"cs" | b"CS" => (Kind::Space, last_name(instruction)),
            b"gs" => (Kind::State, last_name(instruction)),
            b"BDC" | b"DP" => (Kind::Properties, last_name(instruction)),
            _ => return Ok(0),
        };
        self.record_operands(kind, instruction, resources);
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
                self.xobject(&xobject, resources, &states.current)?
            }
            (Kind::Shading, Some(shading)) => self.shading(&shading, resources)?,
            (Kind::Pattern, Some(pattern)) => self.pattern(&pattern, resources)?,
            (Kind::Space, Some(space)) => {
                self.record_spaces_in(&space, resources)?;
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
            (Kind::Properties, Some(Object::Dict(layer))) => self.layer(Some(&layer))?,
            _ => 0,
        })
    }
}

/// What reading `bytes` costs, next to drawing: what is drawn is read again each time.
pub(super) fn reading(bytes: u64) -> u64 {
    bytes / 64
}
