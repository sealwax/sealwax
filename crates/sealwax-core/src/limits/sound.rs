//! Whether a cross-reference is right: hayro then finds each object where it says, and never reads
//! the file from start to end to repair it. Most files are, and what repairing them would take does
//! not matter.
//!
//! What is not sure is wrong: that only takes the time to read the file.

use std::collections::{BTreeMap, HashSet};

use hayro_syntax::object::{Dict, MaybeRef, Object, ObjectIdentifier};
use hayro_syntax::reader::{Reader, ReaderContext, ReaderExt as _};

use super::cross_reference::{Entries, Held, Objects};
use super::inline_images::is_blank;
use super::members::members;
use super::structure::{PARAMETERS, Structure, dictionary_of, has_reference};
use crate::error::Result;

impl<'d> Structure<'d> {
    /// Whether each object `entries` say is written as such is where they say, and can be read.
    pub(super) fn sound_objects(&mut self, entries: &Entries<'d>) -> Result<bool> {
        let Some(root) = root(entries) else {
            return Ok(false);
        };
        // Several sections may say the same.
        let mut seen = HashSet::new();
        for (id, start) in &entries.named {
            if !seen.insert((*id, *start)) {
                continue;
            }
            let mut reader = Reader::new(self.data);
            reader.jump(*start);
            // hayro reads some numbers it does not skip.
            let is_there = reader.clone().skip::<ObjectIdentifier>(false).is_some()
                && reader.read_without_context::<ObjectIdentifier>() == Some(*id);
            reader.skip_white_spaces_and_comments();
            let object = reader.offset();
            let is_read = is_there && reader.skip::<Object<'_>>(false).is_some();
            self.work.read(reader.offset().saturating_sub(*start))?;
            if !is_read || *id == root && !is_catalog(self.data.get(object..)) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether each object `entries` say is in an object stream is there, and the catalog somewhere.
    /// The object streams are within bounds.
    pub(super) fn sound_members(
        &mut self,
        entries: &Entries<'d>,
        objects: &Objects,
    ) -> Result<bool> {
        let Some(root) = root(entries) else {
            return Ok(false);
        };
        let is_encrypted = |trailer: &Dict<'_>| trailer.contains_key(b"Encrypt");
        if !entries.held.is_empty() && entries.trailer.as_ref().is_some_and(is_encrypted) {
            return Ok(false);
        }
        let named: HashSet<_> = entries.named.iter().map(|(id, _)| *id).collect();
        let mut containers: BTreeMap<u32, Vec<&Held>> = BTreeMap::new();
        let mut has_root = named.contains(&root);
        for held in &entries.held {
            has_root |= root == ObjectIdentifier::new(held.number, 0);
            containers.entry(held.container).or_default().push(held);
        }
        let mut in_others = entries.held.iter().map(|held| held.number);
        if !has_root || in_others.any(|number| containers.contains_key(&number)) {
            return Ok(false);
        }
        for (number, held) in containers {
            if !named.contains(&ObjectIdentifier::new(number, 0)) {
                return Ok(false);
            }
            for (_, start) in objects.starts_of(number) {
                if !self.holds(*start, &held, root, objects)? {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// Whether the object stream that starts at `start` has `held` at their places.
    fn holds(
        &mut self,
        start: usize,
        held: &[&Held],
        root: ObjectIdentifier,
        objects: &Objects,
    ) -> Result<bool> {
        self.limits.check_time()?;
        let dict = dictionary_of(self.data, start);
        let stream = dict.map(|dict| self.stream_at(dict)).transpose()?.flatten();
        // Its parameters may change where its objects are.
        let Some(stream) = stream.filter(|it| !has_reference(it.dict(), &PARAMETERS)) else {
            return Ok(false);
        };
        // So may its length, when it ends past the first `endstream`.
        let raw = stream.raw_data();
        let longest = self.longest(&stream, &raw, objects)?;
        let more = longest.get(raw.len()..).unwrap_or_default();
        if !more.iter().all(|byte| is_blank(*byte)) {
            return Ok(false);
        }
        let Ok(data) = stream.decoded_data() else {
            return Ok(false);
        };
        let members = members(&stream, &data).unwrap_or_default();
        Ok(held.iter().all(|held| match members.get(held.index) {
            Some((number, place)) if *number == held.number => {
                root != ObjectIdentifier::new(held.number, 0)
                    || is_catalog(place.clone().and_then(|place| data.get(place)))
            }
            _ => false,
        }))
    }
}

/// The catalog hayro starts from, when it can read all of `entries`.
fn root(entries: &Entries<'_>) -> Option<ObjectIdentifier> {
    let trailer = entries.trailer.as_ref().filter(|_| entries.is_whole)?;
    reference(trailer, b"Root")
}

/// Whether `data` start with a catalog hayro can use.
fn is_catalog(data: Option<&[u8]>) -> bool {
    let mut reader = Reader::new(data.unwrap_or_default());
    let catalog = reader.read_with_context::<Dict<'_>>(&ReaderContext::dummy());
    catalog.is_some_and(|catalog| reference(&catalog, b"Pages").is_some())
}

/// The object entry `key` of `dict` refers to.
pub(super) fn reference(dict: &Dict<'_>, key: &[u8]) -> Option<ObjectIdentifier> {
    match dict.get_raw::<Object<'_>>(key)? {
        MaybeRef::Ref(object) => Some(object.into()),
        MaybeRef::NotRef(_) => None,
    }
}
