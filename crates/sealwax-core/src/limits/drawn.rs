//! What the pages draw, kept as [`Walker`] walks them: a copy of the pages alone leaves the rest
//! behind. What hayro does not read and another reader may draw counts as drawn.

use std::collections::HashSet;

use hayro_syntax::object::{Dict, Name, Object, ObjectIdentifier, Stream};
use hayro_syntax::page::{Page, Resources};

use super::walker::{resource_key, start_of};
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
            self.record_name(&name, resources)?;
        }
        Ok(())
    }

    /// Record all that `resources` names: those of a content that cannot be decoded.
    pub(super) fn record_all(&mut self, resources: &Resources<'a>) -> Result<()> {
        if self.drawn.is_none() || !self.unread.whole.insert(resource_key(resources)) {
            return Ok(());
        }
        for named in [
            &resources.x_objects,
            &resources.patterns,
            &resources.ext_g_states,
            &resources.fonts,
        ] {
            for name in named.keys() {
                self.record_name(&name, resources)?;
            }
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
    pub(super) fn record_other_appearances(&mut self, annotation: &Dict<'a>) -> Result<()> {
        if self.drawn.is_none() {
            return Ok(());
        }
        if let Some(appearances) = annotation.get::<Dict<'a>>(b"AP") {
            self.appearances(&appearances, b"R")?;
            self.appearances(&appearances, b"D")?;
        }
        self.appearances(annotation, b"RO")?;
        Ok(())
    }

    /// Keep what `name` is in `resources`, to walk it once what names it is walked: what is unread
    /// may name all there is, which would nest as deep.
    fn record_name(&mut self, name: &Name<'_>, resources: &Resources<'a>) -> Result<()> {
        self.tick()?;
        let named = [
            (Kind::XObject, &resources.x_objects),
            (Kind::Pattern, &resources.patterns),
            (Kind::State, &resources.ext_g_states),
            (Kind::Font, &resources.fonts),
        ];
        for (kind, named) in named {
            let Some(object) = named.get::<Object<'a>>(name) else {
                continue;
            };
            let start = match &object {
                Object::Stream(stream) => start_of(stream.dict().data()),
                Object::Dict(dict) => start_of(dict.data()),
                _ => continue,
            };
            let key = (kind, start, resource_key(resources));
            if self.unread.known.insert(key) {
                self.unread.pending.push((kind, object, resources.clone()));
            }
        }
        Ok(())
    }

    /// Walk what [`Walker::record_name`] kept.
    pub(super) fn record_pending(&mut self) -> Result<()> {
        while let Some((kind, object, resources)) = self.unread.pending.pop() {
            match (kind, object) {
                (Kind::XObject, Object::Stream(xobject)) => {
                    self.xobject(&xobject, &resources)?;
                }
                (Kind::Pattern, pattern) => {
                    self.pattern(&pattern, &resources)?;
                }
                // The soft mask of a state and the glyphs of a font are forms.
                (Kind::State, Object::Dict(state)) => {
                    self.state_font(&state, &resources)?;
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

/// What a name is looked for as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    XObject,
    Pattern,
    State,
    Font,
}

/// What contents hayro does not read to their end may draw.
#[derive(Default)]
pub(super) struct Unread<'a> {
    pending: Vec<(Kind, Object<'a>, Resources<'a>)>,
    /// What was kept once, with the resources it inherits, by where each is.
    known: HashSet<(Kind, usize, [usize; 7])>,
    /// The resources kept whole.
    whole: HashSet<[usize; 7]>,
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
