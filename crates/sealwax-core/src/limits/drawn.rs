//! What the pages draw, kept as [`Walker`] walks them: a copy of the pages alone leaves the rest
//! behind. What hayro does not read and another reader may draw counts as drawn.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use hayro_syntax::object::{Dict, Name, Object, ObjectIdentifier, Stream};
use hayro_syntax::page::{Page, Resources};

use super::fonts::state_font;
use super::named::{Kind, written};
use super::text::Text;
use super::walker::{CostKey, resource_key, start_of};
use super::{Limits, Walker};
use crate::error::Result;

impl<'a> Walker<'a> {
    /// As [`Walker::new`], keeping what the pages draw ([`Walker::into_drawn`]).
    pub(crate) fn recording(limits: Limits) -> Self {
        let mut walker = Self::new(limits);
        walker.drawn = Some(HashSet::new());
        walker
    }

    /// The forms, images and tiling patterns drawing the pages walked reads, masks included.
    pub(crate) fn into_drawn(self) -> HashSet<ObjectIdentifier> {
        self.drawn.unwrap_or_default()
    }

    pub(super) fn record(&mut self, stream: &Stream<'_>) {
        if let (Some(drawn), Some(id)) = (&mut self.drawn, stream.dict().obj_id()) {
            drawn.insert(id);
        }
    }

    /// Record what `unread` names in `resources`: the end of a content, past where hayro reads.
    pub(super) fn record_unread(&mut self, unread: &[u8], resources: &Resources<'a>) -> Result<()> {
        if self.drawn.is_none() {
            return Ok(());
        }
        for name in names(unread) {
            for kind in DRAWN {
                if !self.record_name(kind, &name, resources)? {
                    self.need(kind, &name);
                }
            }
        }
        Ok(())
    }

    /// Record all that `resources` names: those of a content that cannot be decoded.
    pub(super) fn record_all(&mut self, resources: &Resources<'a>) -> Result<()> {
        if self.drawn.is_none() || !self.unread.whole.insert(resource_key(resources)) {
            return Ok(());
        }
        for kind in DRAWN {
            for name in kind.of(resources).keys() {
                self.record_name(kind, &name, resources)?;
            }
        }
        Ok(())
    }

    /// Keep that the form or the font being walked names what its resources do not have: other
    /// readers then look for it in those of what draws it.
    pub(super) fn need(&mut self, kind: Kind, name: &Name<'_>) {
        if self.drawn.is_some()
            && DRAWN.contains(&kind)
            && let Some((_, needs)) = self.unread.walked.last_mut()
            && needs.len() < MAX_NEEDS
        {
            needs.insert((kind, name.to_vec()));
        }
    }

    /// Start to keep what a form or a font needs.
    pub(super) fn start_needs(&mut self) {
        if self.drawn.is_some() {
            self.unread.walks += 1;
            let walk = self.unread.walks;
            self.unread.walked.push((walk, Needs::new()));
        }
    }

    /// Keep what `key`, now walked, needs.
    pub(super) fn end_needs(&mut self, key: CostKey) {
        if let Some((_, needs)) = self.unread.walked.pop()
            && !needs.is_empty()
        {
            self.unread.needs.insert(key, Rc::new(needs));
        }
    }

    /// Record what `key` needs in `resources`, those of what draws it, which may itself be drawn
    /// with others.
    pub(super) fn record_needs(&mut self, key: &CostKey, resources: &Resources<'a>) -> Result<()> {
        let Some(needs) = self.unread.needs.get(key).cloned() else {
            return Ok(());
        };
        // Once for all the times a content draws it.
        let walk = self.unread.walked.last().map_or(0, |(walk, _)| *walk);
        let drawn = (walk, *key, resource_key(resources));
        if !self.unread.passed_on.insert(drawn) {
            return Ok(());
        }
        for (kind, name) in needs.iter() {
            let name = Name::new_unescaped(name);
            self.record_name(*kind, &name, resources)?;
            self.need(*kind, &name);
        }
        Ok(())
    }

    /// Record all that the resources of `page` name when a part of its content cannot be decoded.
    pub(super) fn record_unreadable(&mut self, page: &Page<'a>) -> Result<()> {
        if self.drawn.is_none() {
            return Ok(());
        }
        let unreadable = match page.raw().get::<Object<'a>>(b"Contents") {
            Some(Object::Stream(content)) => content.decoded_data().is_err(),
            Some(Object::Array(parts)) => parts
                .filter_iter::<Stream<'a>>()
                .any(|part| part.decoded_data().is_err()),
            _ => false,
        };
        if unreadable {
            self.record_all(page.resources())?;
        }
        Ok(())
    }

    /// Record what `annotation` shows under the pointer, or once its redaction is applied.
    pub(super) fn record_other_appearances(
        &mut self,
        annotation: &Dict<'a>,
        resources: &Resources<'a>,
    ) -> Result<()> {
        if self.drawn.is_none() {
            return Ok(());
        }
        if let Some(appearances) = annotation.get::<Dict<'a>>(b"AP") {
            self.appearances(&appearances, b"R", resources)?;
            self.appearances(&appearances, b"D", resources)?;
        }
        self.appearances(annotation, b"RO", resources)?;
        Ok(())
    }

    /// Keep what `name` is in `resources`, if it is there, to walk it once what names it is walked:
    /// what is unread may name all there is, which would nest as deep.
    fn record_name(
        &mut self,
        kind: Kind,
        name: &Name<'_>,
        resources: &Resources<'a>,
    ) -> Result<bool> {
        self.tick()?;
        let Some(object) = kind.of(resources).get::<Object<'a>>(name) else {
            return Ok(false);
        };
        if let Some(written) = written(&object)
            && self
                .unread
                .known
                .insert((kind, start_of(written), resource_key(resources)))
        {
            self.unread.pending.push((kind, object, resources.clone()));
        }
        Ok(true)
    }

    /// Walk what [`Walker::record_name`] kept.
    pub(super) fn record_pending(&mut self) -> Result<()> {
        while let Some((kind, object, resources)) = self.unread.pending.pop() {
            match (kind, object) {
                (Kind::XObject, Object::Stream(xobject)) => {
                    self.xobject(&xobject, &resources, &Text::default())?;
                }
                (Kind::Pattern, pattern) => {
                    self.pattern(&pattern, &resources)?;
                }
                // The soft mask of a state and the glyphs of a font are forms.
                (Kind::State, Object::Dict(state)) => {
                    if let Some(font) = state_font(&state) {
                        self.font(&font, &resources)?;
                    }
                    self.graphics_state(&state, &resources)?;
                }
                (Kind::Font, Object::Dict(font)) => {
                    self.font(&font, &resources)?;
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// What leads to a form, an image or a tiling pattern.
const DRAWN: [Kind; 4] = [Kind::XObject, Kind::Pattern, Kind::State, Kind::Font];
/// The most names a form or a font is known to need.
const MAX_NEEDS: usize = 1024;

/// What a form or a font names that its resources do not have.
type Needs = HashSet<(Kind, Vec<u8>)>;

/// What hayro does not draw, and another reader may.
#[derive(Default)]
pub(super) struct Unread<'a> {
    pending: Vec<(Kind, Object<'a>, Resources<'a>)>,
    /// What was kept once, with the resources it inherits, by where each is.
    known: HashSet<(Kind, usize, [usize; 7])>,
    /// The resources kept whole.
    whole: HashSet<[usize; 7]>,
    /// The forms and fonts walked so far.
    walks: u64,
    /// Those being walked, each in the one before, with what they need.
    walked: Vec<(u64, Needs)>,
    /// What those walked need, when it is something.
    needs: HashMap<CostKey, Rc<Needs>>,
    /// What was looked for already, in which walk and in which resources.
    passed_on: HashSet<(u64, CostKey, [usize; 7])>,
}

/// The names written in `data`, whatever they are there for.
fn names(data: &[u8]) -> impl Iterator<Item = Name<'_>> {
    memchr::memchr_iter(b'/', data).filter_map(|slash| {
        let rest = &data[slash + 1..];
        let end = rest
            .iter()
            .position(|b| {
                matches!(b, b'\0' | b'\t' | b'\n' | b'\x0c' | b'\r' | b' ')
                    || b"()<>[]{}/%".contains(b)
            })
            .unwrap_or(rest.len());
        Name::new_escaped(&rest[..end])
    })
}
