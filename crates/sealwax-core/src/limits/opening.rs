//! What opening a document takes hayro past the streams read in the clear: the object streams of an
//! encrypted one, and the page tree, where a page may be four bytes and each may lead to the same
//! long objects.
//!
//! hayro reads both as it opens the document. So the document is first opened with a catalog of its
//! own, without pages, written after it: hayro then finds and decrypts what is asked for, and
//! nothing else.

use std::fmt::Write as _;
use std::sync::Arc;

use hayro_syntax::object::{Dict, MaybeRef, Object, ObjectIdentifier, Stream};
use hayro_syntax::{LoadPdfError, Pdf};

use super::cross_reference::Objects;
use super::named::written;
use super::page_tree;
use super::structure::{Facts, check_structure_streams, starts_from_last_section};
use super::{Limits, exceeded};
use crate::error::{Error, Result};

/// The number of the catalog written after the document; its pages have the next one.
const CATALOG: u32 = 2_000_000_000;

/// A document checked.
pub(crate) struct Checked {
    pub(crate) data: Vec<u8>,
    /// Whether hayro surely reads it from its last cross-reference section. Otherwise it may look
    /// for a trailer in the whole file.
    pub(crate) is_sound: bool,
}

/// Check what hayro reads to open the document in `data`, and give it back.
pub(crate) fn check_opening(data: Vec<u8>, password: &str, limits: &Limits) -> Result<Checked> {
    let Some(facts) = check_structure_streams(&data, limits)? else {
        let is_sound = starts_from_last_section(&data, limits)?;
        return Ok(Checked { data, is_sound });
    };
    let mut data = data;
    let mut encryption = None;
    for said in &facts.encryptions {
        let opens;
        (data, opens) = check_encrypted(data, said, &facts, password, limits)?;
        encryption = encryption.or(opens.then_some(said));
    }
    if encryption.is_none() && !facts.encryptions.is_empty() {
        return Err(Error::PasswordRequired);
    }
    let previous = facts.section.map(|at| format!("/Prev {at}"));
    let trailer = format!(
        "{} {}",
        encryption.map_or("", |it| it.entries.as_str()),
        previous.unwrap_or_default()
    );
    let data = with_own_catalog(data, &[], &trailer, password, |pdf| match pdf {
        Ok(pdf) => page_tree::check(pdf, &facts.catalogs, limits),
        // hayro does not open the document either, or says why.
        Err(_) => Ok(()),
    })?;
    let is_sound = facts.is_sound;
    Ok(Checked { data, is_sound })
}

/// How a trailer says a document is encrypted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Encryption {
    /// Its `/Encrypt` and `/ID`, as entries of another trailer.
    entries: String,
    /// The objects these are in, when they are in others.
    objects: Vec<ObjectIdentifier>,
}

impl Encryption {
    /// That of the document of `trailer`, if it is encrypted.
    pub(super) fn of(trailer: &Dict<'_>) -> Option<Self> {
        let mut entries = String::new();
        let mut objects = Vec::new();
        trailer.get_raw::<Object<'_>>(b"Encrypt")?;
        for key in ["Encrypt", "ID"] {
            let written = match trailer.get_raw::<Object<'_>>(key) {
                Some(MaybeRef::Ref(object)) => {
                    let id = ObjectIdentifier::from(object);
                    objects.push(id);
                    format!("{} {} R", id.obj_number, id.gen_number)
                }
                Some(MaybeRef::NotRef(Object::Array(items))) => {
                    format!("[{}]", latin1(items.data()))
                }
                Some(MaybeRef::NotRef(value)) => latin1(written(&value)?),
                None => continue,
            };
            let _ = write!(entries, "/{key} {written} ");
        }
        Some(Self { entries, objects })
    }
}

/// `data` as text of as many characters: what is written back by [`bytes_of`].
fn latin1(data: &[u8]) -> String {
    data.iter().copied().map(char::from).collect()
}

fn bytes_of(text: &str) -> impl Iterator<Item = u8> {
    text.chars().map(|c| u8::try_from(c).unwrap_or(b' '))
}

/// Check that the object streams of a document encrypted as `encryption` says decode, together, to
/// at most [`Limits::max_stream_bytes`]. Tells too whether `password` opens it, as far as known.
fn check_encrypted(
    data: Vec<u8>,
    encryption: &Encryption,
    facts: &Facts,
    password: &str,
    limits: &Limits,
) -> Result<(Vec<u8>, bool)> {
    let mut data = data;
    let mut opens = true;
    let mut total = 0;
    let others = encryption.objects.iter().chain(&facts.lengths);
    let others: Vec<_> = others
        .filter_map(|id| Some((*id, place_of(&facts.objects, *id)?)))
        .collect();
    // Without one of these, hayro reads the document as it is written.
    let is_there = |id: &ObjectIdentifier| others.iter().any(|(there, _)| there == id);
    if !encryption.objects.iter().all(is_there) {
        return Ok((data, true));
    }
    // An object may be written several times: hayro finds one or another.
    let written = facts.containers.iter().map(|(_, starts)| starts.len());
    for nth in 0..written.max().unwrap_or(0) {
        limits.check_time()?;
        let containers = facts.containers.iter();
        let containers = containers.filter_map(|(number, starts)| {
            Some((ObjectIdentifier::new(*number, 0), *starts.get(nth)?))
        });
        let containers: Vec<_> = containers.collect();
        let objects = [&others[..], &containers].concat();
        data = with_own_catalog(data, &objects, &encryption.entries, password, |pdf| {
            match pdf {
                Ok(pdf) => {
                    let ids = containers.iter().map(|(id, _)| *id);
                    total = count_streams(pdf, ids, total, limits)?;
                }
                Err(LoadPdfError::Decryption(_)) => opens = false,
                Err(LoadPdfError::Invalid) => return Err(exceeded("max_stream_bytes")),
            }
            Ok(())
        })?;
        if !opens {
            break;
        }
    }
    Ok((data, opens))
}

/// What the streams `ids` of `pdf` decode to, `total` included.
fn count_streams(
    pdf: &Pdf,
    ids: impl Iterator<Item = ObjectIdentifier>,
    total: u64,
    limits: &Limits,
) -> Result<u64> {
    let mut total = total;
    for id in ids {
        if let Some(stream) = pdf.xref().get::<Stream<'_>>(id) {
            let left = limits.max_stream_bytes.saturating_sub(total);
            total = total.saturating_add(limits.count(&stream, left)?);
        }
    }
    Ok(total)
}

/// Where object `id` is, if it is written somewhere: the last place, which repairing a file keeps.
fn place_of(objects: &Objects, id: ObjectIdentifier) -> Option<usize> {
    objects.starts_of(id.obj_number).last().map(|(_, at)| *at)
}

struct Shared(Vec<u8>);

impl AsRef<[u8]> for Shared {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

/// Open the document in `data` with a catalog of its own, which knows `objects` and has the entries
/// `trailer`, for `check`. Gives `data` back.
fn with_own_catalog(
    data: Vec<u8>,
    objects: &[(ObjectIdentifier, usize)],
    trailer: &str,
    password: &str,
    check: impl FnOnce(std::result::Result<&Pdf, LoadPdfError>) -> Result<()>,
) -> Result<Vec<u8>> {
    let mut data = data;
    let size = data.len();
    let added = own_catalog(size, objects, trailer);
    data.reserve_exact(added.len());
    data.extend(added);
    let shared = Arc::new(Shared(data));
    {
        let pdf = Pdf::new_with_password(Arc::clone(&shared), password);
        check(pdf.as_ref().map_err(|error| *error))?;
    }
    let mut data = match Arc::try_unwrap(shared) {
        Ok(shared) => shared.0,
        Err(shared) => shared.0.clone(),
    };
    data.truncate(size);
    Ok(data)
}

/// What is written after a document of `size` bytes to give it that catalog.
fn own_catalog(size: usize, objects: &[(ObjectIdentifier, usize)], trailer: &str) -> Vec<u8> {
    let pages = CATALOG + 1;
    let catalog = format!("\n{CATALOG} 0 obj\n<< /Type /Catalog /Pages {pages} 0 R >>\nendobj\n");
    let tree = format!("{pages} 0 obj\n<< /Type /Pages /Kids [] /Count 0 >>\nendobj\n");
    let (first, second) = (size + 1, size + catalog.len());
    let section = second + tree.len();
    let mut added =
        format!("{catalog}{tree}xref\n{CATALOG} 2\n{first:010} 00000 n \n{second:010} 00000 n \n");
    for (id, at) in objects {
        let _ = write!(
            added,
            "{} 1\n{at:010} {:05} n \n",
            id.obj_number, id.gen_number
        );
    }
    let _ = write!(
        added,
        "trailer\n<< /Size {} /Root {CATALOG} 0 R {trailer} >>\nstartxref\n{section}\n%%EOF\n",
        pages + 1
    );
    bytes_of(&added).collect()
}
