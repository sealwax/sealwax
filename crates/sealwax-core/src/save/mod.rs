//! Saving a document: in full, or as an incremental update.
//!
//! - **Full:** every object reachable from the trailer (`/Root`, `/Info`), renumbered from 1
//!   in breadth-first order, decrypted, stream data copied as is (still encoded). Unreachable
//!   objects are dropped and references to missing objects become `null`.
//! - **Incremental:** the input bytes untouched, then the modified and added objects, then a
//!   cross-reference section of the same kind as the last one, whose `/Prev` points to it.

mod encrypted;
mod incremental;
mod options;
mod pages;
mod xref;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};

use crate::document::{Document, OpenOptions};
use crate::error::{Error, Result};
use crate::limits::Limits;
use crate::object::{Dict, ObjId, Object, StreamData};
use crate::serialize::{self, Refs, SameRefs};
use crate::trailer::XrefKind;

use encrypted::Encrypted;
pub(crate) use incremental::incremental;
pub use options::{SaveOptions, XrefFormat};
use pages::page_patches;
use xref::{Entry, Packer, digest, finish};

/// PDF 1.7, the base of PDF/A-2 and PDF/A-3, then a comment of four bytes above 127 so that
/// the file reads as binary (ISO 19005-2, 6.1.2).
const HEADER: &[u8] = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n";

/// Old identifier to new one, for the objects a full save writes.
struct Renumbered(HashMap<ObjId, ObjId>);

impl Renumbered {
    /// The objects of `order` numbered from 1, and how many there are.
    fn of(order: &[ObjId]) -> Result<(Self, u32)> {
        let count = u32::try_from(order.len()).map_err(|_| Error::LimitExceeded {
            what: "object_count",
        })?;
        let numbers = order.iter().zip(1..=count);
        let numbers = numbers.map(|(old, number)| (*old, ObjId::new(number)));
        Ok((Self(numbers.collect()), count))
    }
}

impl Refs for Renumbered {
    fn map(&self, id: ObjId) -> Option<ObjId> {
        self.0.get(&id).copied()
    }
}

/// What a full save reads: the document, with the page patches over it.
///
/// Each object is read from the document once, then served from memory: in a damaged file,
/// hayro can resolve the same identifier to another object once it has repaired its
/// cross-reference (hayro issue #1746), and the graph walked must be the graph written.
struct Source<'a> {
    doc: &'a Document,
    patches: HashMap<ObjId, Object>,
    read: RefCell<HashMap<ObjId, Option<Object>>>,
}

impl<'a> Source<'a> {
    fn new(doc: &'a Document) -> Self {
        Self {
            doc,
            patches: HashMap::new(),
            read: RefCell::new(HashMap::new()),
        }
    }

    fn load(&self, id: ObjId) -> Result<Option<Object>> {
        if let Some(object) = self.patches.get(&id) {
            return Ok(Some(object.clone()));
        }
        if let Some(object) = self.read.borrow().get(&id) {
            return Ok(object.clone());
        }
        let object = self.doc.load(id, StreamData::Copy)?;
        self.read.borrow_mut().insert(id, object.clone());
        Ok(object)
    }
}

pub(crate) fn full(doc: &Document, options: &SaveOptions) -> Result<Vec<u8>> {
    doc.check_time()?;
    // Readers refuse a file without pages, hayro included: it could not be read back.
    if doc.page_count() == 0 {
        return Err(Error::Unsupported {
            what: "saving a document without pages",
        });
    }
    let mut source = Source::new(doc);
    source.patches = page_patches(&source)?;
    let catalog = doc.catalog_id();
    let roots: Vec<ObjId> = [Some(catalog), doc.info_id()]
        .into_iter()
        .flatten()
        .collect();
    let order = reachable(&source, &roots)?;
    let (refs, count) = Renumbered::of(&order)?;
    let new_catalog = refs.map(catalog).ok_or(Error::Malformed)?;

    let known_id = doc.base_trailer().id().map(|(first, _)| first);
    let mut encrypted = Encrypted::of(options, known_id.as_deref(), count + 1)?;
    let first_object_stream = count + 1 + u32::from(encrypted.is_some());

    let mut out = HEADER.to_vec();
    let mut entries: Vec<(u32, Entry)> = vec![(0, Entry::Free)];
    let mut packer = Packer::new(first_object_stream);
    for (old, number) in order.iter().zip(1..=count) {
        if number.is_multiple_of(1024) {
            doc.check_time()?;
        }
        // Every object of `order` was read in the first pass.
        let object = source.load(*old)?.unwrap_or(Object::Null);
        let security = encrypted.as_mut().map(|encrypted| &mut encrypted.security);
        if packs(options, &object, *old == catalog) {
            // Its strings are encrypted with the object stream it goes in.
            packer.push(number, &object, &refs, &mut out, &mut entries, security);
        } else {
            let object = match security {
                Some(security) => security.object(number, &object),
                None => object,
            };
            entries.push((number, Entry::InFile(out.len(), 0)));
            serialize::indirect(&mut out, ObjId::new(number), &object, &refs);
        }
    }
    let security = encrypted.as_mut().map(|encrypted| &mut encrypted.security);
    packer.flush(&mut out, &mut entries, security);
    if let Some(encrypted) = &encrypted {
        encrypted.write_dictionary(&mut out, &mut entries);
    }

    let second_id = digest(&out, doc.limits())?;
    let first_id = match &encrypted {
        Some(encrypted) => encrypted.id.clone(),
        None => known_id.unwrap_or_else(|| second_id.clone()),
    };
    let mut trailer = Dict::new();
    trailer.insert("Root", new_catalog);
    if let Some(encrypted) = &encrypted {
        trailer.insert("Encrypt", ObjId::new(encrypted.number));
    }
    if let Some(info) = doc.info_id().and_then(|id| refs.map(id)) {
        trailer.insert("Info", info);
    }
    trailer.insert(
        "ID",
        vec![Object::String(first_id), Object::String(second_id)],
    );
    let (kind, xref_number) = match options.xref {
        XrefFormat::Table => (XrefKind::Table, None),
        XrefFormat::Stream => (XrefKind::Stream, Some(packer.next_number)),
    };
    let size = xref_number.unwrap_or(packer.next_number - 1) + 1;
    trailer.insert("Size", size);
    finish(&mut out, kind, entries, trailer, xref_number);
    let password = options.encrypt.as_ref().map(|e| e.user_password.as_str());
    check(doc, &out, false, password)?;
    Ok(out)
}

/// The document as it stands, every object it reaches written under its own number, decrypted,
/// with a cross-reference table: for a process that reads it again and changes the document
/// through those numbers (redaction) when an incremental save cannot be made (an encrypted
/// input, a cross-reference repaired). Not a file to hand out: nothing is encrypted again.
pub(crate) fn keeping_numbers(doc: &Document) -> Result<Vec<u8>> {
    doc.check_time()?;
    if doc.page_count() == 0 {
        return Err(Error::Unsupported {
            what: "saving a document without pages",
        });
    }
    let mut source = Source::new(doc);
    source.patches = page_patches(&source)?;
    let catalog = doc.catalog_id();
    let roots: Vec<ObjId> = [Some(catalog), doc.info_id()]
        .into_iter()
        .flatten()
        .collect();
    let mut order = reachable(&source, &roots)?;
    order.sort();
    order.dedup_by_key(|id| id.number);
    let mut out = HEADER.to_vec();
    let mut entries: Vec<(u32, Entry)> = vec![(0, Entry::Free)];
    for (index, id) in order.iter().enumerate() {
        if index % 1024 == 1023 {
            doc.check_time()?;
        }
        let object = source.load(*id)?.unwrap_or(Object::Null);
        entries.push((id.number, Entry::InFile(out.len(), id.generation)));
        serialize::indirect(&mut out, *id, &object, &SameRefs);
    }
    let mut trailer = Dict::new();
    trailer.insert("Root", catalog);
    if let Some(info) = doc.info_id() {
        trailer.insert("Info", info);
    }
    trailer.insert("Size", order.last().map_or(1, |id| id.number + 1));
    finish(&mut out, XrefKind::Table, entries, trailer, None);
    Ok(out)
}

/// A save is read back before it is returned: it must open and, when nothing was modified, have
/// the input's pages and geometry. On a damaged input a broken output would otherwise go
/// unnoticed until a reader, or a signature, fails on it.
///
/// An incremental update must have the current page count, including any appended pages.
///
/// The document's deadline holds for this reading too, and is checked once more before the save
/// is returned.
fn check(doc: &Document, out: &[u8], incremental: bool, password: Option<&str>) -> Result<()> {
    let mut options = OpenOptions::default().limits(Limits {
        deadline: doc.limits().deadline,
        ..Limits::default()
    });
    if let Some(password) = password {
        options = options.password(password.to_owned());
    }
    let saved = Document::open(out.to_vec(), &options).map_err(|error| match error {
        Error::Timeout => Error::Timeout,
        _ => Error::SaveCheck {
            what: "the saved document does not open",
        },
    })?;
    let unmodified = doc.overlay().is_empty() && doc.info_id() == doc.base_trailer().info();
    // Pages appended (a merge) must all be there too.
    let appended = !doc.appended.is_empty();
    if (unmodified || incremental || appended) && saved.page_count() != doc.page_count() {
        return Err(Error::SaveCheck { what: "page count" });
    }
    if unmodified && saved.geometry() != doc.geometry() {
        return Err(Error::SaveCheck {
            what: "page geometry",
        });
    }
    doc.check_time()
}

/// The objects reachable from `roots`, breadth first, those that exist only.
fn reachable(source: &Source<'_>, roots: &[ObjId]) -> Result<Vec<ObjId>> {
    let mut order = Vec::new();
    let mut seen: HashSet<ObjId> = roots.iter().copied().collect();
    let mut queue: VecDeque<ObjId> = roots.iter().copied().collect();
    while let Some(id) = queue.pop_front() {
        if order.len() % 1024 == 1023 {
            source.doc.check_time()?;
        }
        let Some(object) = source.load(id)? else {
            continue;
        };
        order.push(id);
        visit_refs(&object, &mut |reference| {
            if seen.insert(reference) {
                queue.push_back(reference);
            }
        });
    }
    Ok(order)
}

pub(crate) fn visit_refs(object: &Object, found: &mut impl FnMut(ObjId)) {
    match object {
        Object::Ref(id) => found(*id),
        Object::Array(items) => items.iter().for_each(|item| visit_refs(item, found)),
        Object::Dict(dict) => dict.iter().for_each(|(_, value)| visit_refs(value, found)),
        Object::Stream(stream) => stream
            .dict
            .iter()
            .for_each(|(_, value)| visit_refs(value, found)),
        _ => {}
    }
}

/// Whether a full save packs `object` into an object stream rather than writing it in the file
/// itself: with a cross-reference stream, every object that is not a stream.
///
/// The catalog of an encrypted save stays out: readers exist that do not open an encrypted file
/// whose catalog is in an object stream (qpdf keeps it out too, for Adobe Reader 8.0.0).
fn packs(options: &SaveOptions, object: &Object, is_catalog: bool) -> bool {
    let encrypted_catalog = is_catalog && options.encrypt.is_some();
    options.xref == XrefFormat::Stream && !matches!(object, Object::Stream(_)) && !encrypted_catalog
}
