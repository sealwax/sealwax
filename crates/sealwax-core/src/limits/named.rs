//! What contents name in their resources. hayro reads it again each time, however long it is.

use std::collections::HashMap;

use hayro_syntax::object::{Dict, Name, Object};
use hayro_syntax::page::Resources;

use super::Walker;
use super::walker::reading;
use super::work::as_u64;
use crate::error::Result;

/// The bytes of an object that take no longer to read than an operator.
const SHORT: usize = 512;

/// What a name is looked for as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    XObject,
    Pattern,
    State,
    Font,
    Space,
    Shading,
    Properties,
}

impl Kind {
    pub(super) fn of<'b, 'a>(self, resources: &'b Resources<'a>) -> &'b Dict<'a> {
        match self {
            Self::XObject => &resources.x_objects,
            Self::Pattern => &resources.patterns,
            Self::State => &resources.ext_g_states,
            Self::Font => &resources.fonts,
            Self::Space => &resources.color_spaces,
            Self::Shading => &resources.shadings,
            Self::Properties => &resources.properties,
        }
    }

    /// The entry of the resources that holds them.
    pub(super) fn entry(self) -> &'static [u8] {
        match self {
            Self::XObject => b"XObject",
            Self::Pattern => b"Pattern",
            Self::State => b"ExtGState",
            Self::Font => b"Font",
            Self::Space => b"ColorSpace",
            Self::Shading => b"Shading",
            Self::Properties => b"Properties",
        }
    }
}

/// An object, and what reading it costs.
pub(super) type Named<'a> = (Option<Object<'a>>, u64);

/// What a content named so far: most name the same few objects again and again.
pub(super) type Known<'a> = HashMap<(Kind, Vec<u8>), Named<'a>>;

/// The longest object kept in [`Known`].
const MAX_KNOWN: usize = 1 << 16;

impl<'a> Walker<'a> {
    /// What `resources` call `name`.
    pub(super) fn named(
        &mut self,
        kind: Kind,
        name: Option<&Name<'_>>,
        resources: &Resources<'a>,
    ) -> Result<Named<'a>> {
        let Some(name) = name else {
            return Ok((None, 0));
        };
        self.record_used(kind, name, resources);
        let Some(object) = kind.of(resources).get::<Object<'a>>(name) else {
            self.need(kind, name);
            return Ok((None, 0));
        };
        let bytes = written(&object).map_or(0, <[u8]>::len);
        let cost = self.read(bytes)?;
        // A font is kept for each content, and only compared; one too long to keep is read again.
        let cost = if kind == Kind::Font && bytes <= MAX_KNOWN {
            cost / 16
        } else {
            cost
        };
        Ok((Some(object), cost))
    }

    /// As [`Walker::named`], for a content that named `known`.
    pub(super) fn named_again(
        &mut self,
        kind: Kind,
        name: Option<&Name<'_>>,
        resources: &Resources<'a>,
        known: &mut Known<'a>,
    ) -> Result<Named<'a>> {
        let Some(name) = name else {
            return Ok((None, 0));
        };
        let key = (kind, name.to_vec());
        if let Some(named) = known.get(&key) {
            return Ok(named.clone());
        }
        let named = self.named(kind, Some(name), resources)?;
        let written = named.0.as_ref().and_then(written);
        if written.is_none_or(|written| written.len() <= MAX_KNOWN) {
            known.insert(key, named.clone());
        }
        Ok(named)
    }

    /// Look at the clock as often as reading an object of `bytes` asks, and tell what it costs past
    /// the operator that names it.
    pub(super) fn read(&mut self, bytes: usize) -> Result<u64> {
        self.take_readable(bytes)?;
        self.ticks(u32::try_from(bytes / 256).unwrap_or(u32::MAX))?;
        Ok(reading(as_u64(bytes.saturating_sub(SHORT))))
    }
}

/// How `object` is written, when it holds others; the dictionary of a stream.
pub(super) fn written<'a>(object: &Object<'a>) -> Option<&'a [u8]> {
    match object {
        Object::Array(array) => Some(array.data()),
        Object::Dict(dict) => Some(dict.data()),
        Object::Stream(stream) => Some(stream.dict().data()),
        _ => None,
    }
}
