//! The objects of a document: read, what was changed laid over the input, changed and added.

use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use hayro_syntax::object::{Dict, Object as HayroObject};

use crate::document::{Document, MAX_OBJECT_NUMBER};
use crate::error::{Error, Result};
use crate::object::{Converter, ObjId, Object, StreamData};
use crate::save;

/// The highest object number defined in `data` by an `N G obj` header, whatever the
/// cross-reference says. A header in a comment (after a `%` on its line) is none, and a number
/// past [`MAX_OBJECT_NUMBER`] is not counted: new objects take free numbers below it.
fn highest_defined(data: &[u8]) -> u32 {
    let mut highest = 0;
    let mut at = 0;
    while at + 3 <= data.len() {
        if &data[at..at + 3] != b"obj" {
            at += 1;
            continue;
        }
        let mut i = at;
        let mut fields: [Option<u64>; 2] = [None, None];
        for field in &mut fields {
            let space_end = i;
            while i > 0 && data[i - 1].is_ascii_whitespace() {
                i -= 1;
            }
            if i == space_end {
                break;
            }
            let digits_end = i;
            while i > 0 && data[i - 1].is_ascii_digit() && digits_end - i < 10 {
                i -= 1;
            }
            if i == digits_end {
                break;
            }
            *field = std::str::from_utf8(&data[i..digits_end])
                .ok()
                .and_then(|digits| digits.parse().ok());
        }
        let line_start = data[..i]
            .iter()
            .rposition(|b| *b == b'\n' || *b == b'\r')
            .map_or(0, |p| p + 1);
        let in_comment = data[line_start..i].contains(&b'%');
        if let [Some(_), Some(number)] = fields
            && !in_comment
            && let Ok(number) = u32::try_from(number)
            && number <= MAX_OBJECT_NUMBER
        {
            highest = highest.max(number);
        }
        at += 3;
    }
    highest
}

impl Document {
    /// An indirect object, modified if it was, as an owned copy; `None` when it does not exist.
    ///
    /// # Errors
    /// [`Error::LimitExceeded`] when the object nests deeper than sealwax accepts.
    pub fn object(&self, id: ObjId) -> Result<Option<Object>> {
        self.load(id, StreamData::Copy)
    }

    /// An indirect object as [`Document::object`] returns it, but a stream of the input comes
    /// without its data: to read dictionaries without copying what streams hold.
    ///
    /// # Errors
    /// [`Error::LimitExceeded`] when the object nests deeper than sealwax accepts.
    pub fn object_without_data(&self, id: ObjId) -> Result<Option<Object>> {
        self.load(id, StreamData::Skip)
    }

    /// The objects reachable from the catalog and the document information dictionary, modified
    /// and added ones included, breadth first: what a full save writes.
    ///
    /// # Errors
    /// [`Error::LimitExceeded`] when an object nests deeper than sealwax accepts.
    pub fn reachable_objects(&self) -> Result<Vec<ObjId>> {
        let roots: Vec<ObjId> = [Some(self.catalog_id()), self.info]
            .into_iter()
            .flatten()
            .collect();
        let mut order = Vec::new();
        let mut seen: HashSet<ObjId> = roots.iter().copied().collect();
        let mut queue: VecDeque<ObjId> = roots.into_iter().collect();
        while let Some(id) = queue.pop_front() {
            if order.len() % 1024 == 1023 {
                self.check_time()?;
            }
            let Some(object) = self.load(id, StreamData::Skip)? else {
                continue;
            };
            order.push(id);
            save::visit_refs(&object, &mut |reference| {
                if seen.insert(reference) {
                    queue.push_back(reference);
                }
            });
        }
        Ok(order)
    }

    /// Stage a compound edit against the same input and commit it only after every step succeeds.
    #[doc(hidden)]
    pub fn try_edit<T, E>(
        &mut self,
        edit: impl FnOnce(&mut Self) -> std::result::Result<T, E>,
    ) -> std::result::Result<T, E> {
        let mut staged = Self {
            pdf: Arc::clone(&self.pdf),
            trailer: self.trailer.clone(),
            overlay: self.overlay.clone(),
            page_index: self.page_index.clone(),
            direct: self.direct.clone(),
            strays: self.strays.clone(),
            catalog: self.catalog.clone(),
            appended: self.appended.clone(),
            rotations: self.rotations.clone(),
            crop_boxes: self.crop_boxes.clone(),
            user_units: self.user_units.clone(),
            info: self.info,
            next_number: self.next_number,
            highest_defined: self.highest_defined.clone(),
            geometry: self.geometry.clone(),
            limits: self.limits,
            checked: Mutex::default(),
            streams: Mutex::default(),
            view: Mutex::default(),
            redacted: self.redacted,
        };
        let result = edit(&mut staged)?;
        *self = staged;
        Ok(result)
    }

    /// Replace an indirect object, or create it under that identifier.
    pub fn set_object(&mut self, id: ObjId, object: Object) {
        self.next_number = self.next_number.max(id.number.saturating_add(1));
        self.overlay.insert(id, object);
        // What was read again no longer stands.
        if let Ok(view) = self.view.get_mut() {
            *view = None;
        }
    }

    /// Add an indirect object under a new number, and return its identifier.
    ///
    /// # Errors
    /// [`Error::LimitExceeded`] when no object number up to [`MAX_OBJECT_NUMBER`] is free,
    /// [`Error::Timeout`] past the deadline of the document's limits.
    pub fn add_object(&mut self, object: Object) -> Result<ObjId> {
        let id = ObjId::new(self.next_free_number()?);
        self.set_object(id, object);
        Ok(id)
    }

    /// A number used neither by the input nor by the overlay: the lowest from `next_number`, else,
    /// past [`MAX_OBJECT_NUMBER`], the lowest from 1. The input's `/Size` can be wrong or
    /// unreadable, and an object hayro cannot read whole can still be a page it read as a
    /// dictionary: numbers start above every object the file defines, and skip whatever reads.
    pub(crate) fn next_free_number(&self) -> Result<u32> {
        self.free_number_from(self.next_number)
    }

    /// As [`Document::next_free_number`], from `first` on.
    pub(crate) fn free_number_from(&self, first: u32) -> Result<u32> {
        let highest = *self
            .highest_defined
            .get_or_init(|| highest_defined(self.pdf.data().as_ref()));
        let start = first.max(highest.saturating_add(1)).max(1);
        let xref = self.pdf.xref();
        let used = |number: u32| {
            let id = ObjId::new(number);
            self.overlay.contains_key(&id)
                || self.page_index.contains_key(&id)
                || xref.get::<HayroObject<'_>>(id.to_hayro()).is_some()
                || xref.get::<Dict<'_>>(id.to_hayro()).is_some()
        };
        let upward = start..=MAX_OBJECT_NUMBER;
        let below = 1..start.min(MAX_OBJECT_NUMBER.saturating_add(1));
        for (tried, number) in upward.chain(below).enumerate() {
            if tried % 4096 == 4095 {
                self.limits.check_time()?;
            }
            if !used(number) {
                return Ok(number);
            }
        }
        Err(Error::LimitExceeded {
            what: "object numbers",
        })
    }

    pub(crate) fn load(&self, id: ObjId, stream_data: StreamData) -> Result<Option<Object>> {
        if let Some(object) = self.overlay.get(&id) {
            return Ok(Some(object.clone()));
        }
        if id == self.catalog_id()
            && let Some(catalog) = &self.catalog
        {
            return Ok(Some(catalog.clone()));
        }
        let converter = Converter {
            decrypted: self.trailer.encrypted(),
            stream_data,
        };
        // A page object is the dictionary hayro's page tree read when the document was opened.
        // Read again, it can resolve to another object: once hayro has repaired a damaged
        // cross-reference, an object defined twice is the later definition (hayro issue #1746),
        // and the pages the document counts and measures would no longer be the pages it saves.
        if let Some(page) = self
            .page_index
            .get(&id)
            .and_then(|index| self.pdf.pages().get(*index))
        {
            let mut dict = converter.dict_of(page.raw())?;
            self.name_parent(page.raw(), &mut dict);
            return Ok(Some(Object::Dict(dict)));
        }
        let xref = self.pdf.xref();
        // Read as a dictionary, hayro accepts some damage it refuses when reading any object.
        let Some(read) = xref
            .get::<HayroObject<'_>>(id.to_hayro())
            .or_else(|| xref.get::<Dict<'_>>(id.to_hayro()).map(HayroObject::Dict))
        else {
            return Ok(None);
        };
        let node = match &read {
            HayroObject::Dict(node) => Some(node.clone()),
            _ => None,
        };
        let mut object = converter.indirect(read)?;
        if let (Some(node), Object::Dict(dict)) = (node, &mut object) {
            self.name_parent(&node, dict);
        }
        Ok(Some(object))
    }

    /// Write in `dict`, read from `node`, the parent it has in the page tree and does not name.
    fn name_parent(&self, node: &Dict<'_>, dict: &mut crate::object::Dict) {
        let above = self.strays.above(node);
        if let Some(parent) = above.and_then(|id| ObjId::from_hayro(id.into())) {
            dict.insert("Parent", parent);
        }
    }
}
