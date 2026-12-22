//! The trailer of the document as read: hayro-syntax keeps it private, and saving needs it.
//!
//! A full save carries over `/Info` and the first half of `/ID`. An incremental save also
//! needs where the last cross-reference section starts (its `/Prev`) and its kind, since an
//! update is written in the same kind as the section it follows.

mod section;

use std::collections::HashSet;

use hayro_syntax::Pdf;
use hayro_syntax::object::{Array as HayroArray, Dict as HayroDict, Stream as HayroStream};

use crate::limits::{Limits, last_section, last_trailer};
use crate::object::{Dict, ObjId, Object};

use section::{
    after_last_keyword, converted, names, read_dict, read_section, section_at, startxref,
    string_at_start,
};

/// Entries of one section checked at most before an incremental save; beyond, the section is
/// not trusted.
const MAX_CHECKED_ENTRIES: usize = 4_000_000;

/// Sections of the `/Prev` chain checked at most before an incremental save.
const MAX_SECTIONS: usize = 1_000;

/// The kind of a cross-reference section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum XrefKind {
    /// `xref` table followed by `trailer`.
    Table,
    /// Cross-reference stream (PDF 1.5).
    Stream,
}

/// The trailer of the last cross-reference section of the input.
#[derive(Debug, Clone)]
pub(crate) struct BaseTrailer {
    /// Offset of the last section, when it has [`BaseTrailer::dict`]. `None` when that is of
    /// another, the cross-reference having to be repaired, and when `startxref` is too far from the
    /// end for others to find it. Its entries are only checked by [`BaseTrailer::is_sound`].
    pub(crate) startxref: Option<usize>,
    pub(crate) kind: XrefKind,
    /// The trailer dictionary (of the cross-reference stream, for that kind). Empty when none
    /// matching the catalog was found, or it cannot be read.
    pub(crate) dict: Dict,
}

impl BaseTrailer {
    /// The trailer hayro opened `pdf` with, its catalog being `root`: that of the last section when
    /// it surely reads the document from there (`is_sound`). Otherwise it may have taken the last
    /// of the file that leads to that catalog, be it that of a table or of a stream: of the two,
    /// the one that says the document is encrypted counts.
    ///
    /// # Errors
    /// As reading the file from start to end, when its cross-reference had to be repaired, and
    /// [`crate::Error::LimitExceeded`] when that of an encrypted document nests deeper than sealwax
    /// accepts: passing over it, the document would seem not to be encrypted.
    pub(crate) fn read(pdf: &Pdf, is_sound: bool, limits: &Limits) -> crate::Result<Self> {
        let (data, root) = (pdf.data().as_ref(), pdf.xref().root_id());
        let encrypted = |dict: &HayroDict<'_>| dict.contains_key(b"Encrypt");
        // hayro looks for `startxref` in the whole file.
        let section = last_section(data).and_then(|at| read_section(data, at));
        let section = section.filter(|(_, dict)| names(dict, root));
        let of_section = section.as_ref().map(|(_, dict)| dict.clone());
        let found = match of_section {
            Some(dict) if is_sound || encrypted(&dict) => Some(dict),
            of_section => {
                let last = last_trailer(data, root, limits)?;
                let last = last.and_then(|at| read_dict(data, at));
                let of_section = of_section.filter(|_| !last.as_ref().is_some_and(encrypted));
                of_section
                    .or(last)
                    .or_else(|| after_last_keyword(data, root))
            }
        };
        // An update can follow the last section when it is what the document was read with, and is
        // near the end, where others look for it.
        let last = section.filter(|(_, dict)| found.as_ref() == Some(dict));
        Ok(Self {
            startxref: last.as_ref().and_then(|_| startxref(data)),
            kind: last.map_or(XrefKind::Table, |(kind, _)| kind),
            dict: match found.map(|dict| (encrypted(&dict), converted(&dict))) {
                None | Some((false, Err(_))) => Dict::default(),
                Some((_, dict)) => dict?,
            },
        })
    }

    pub(crate) fn revisions_after(
        &self,
        data: &[u8],
        end: usize,
        limits: &Limits,
    ) -> crate::Result<Option<usize>> {
        let Some(signed) = data.get(..end).and_then(startxref) else {
            return Ok(None);
        };
        let mut offset = self.startxref;
        let mut seen = HashSet::new();
        while let Some(at) = offset {
            limits.check_time()?;
            if at == signed {
                return Ok(Some(seen.len()));
            }
            if at < end || !seen.insert(at) || seen.len() > MAX_SECTIONS {
                break;
            }
            offset = section_at(data, at)
                .and_then(|(_, dict)| usize::try_from(dict.get(b"Prev")?.as_i64()?).ok());
        }
        Ok(None)
    }

    pub(crate) fn info(&self) -> Option<ObjId> {
        self.dict.get(b"Info").and_then(Object::as_ref_id)
    }

    /// The two halves of `/ID`, when both are strings.
    pub(crate) fn id(&self) -> Option<(Vec<u8>, Vec<u8>)> {
        match self.dict.get(b"ID")?.as_array()? {
            [Object::String(first), Object::String(second), ..] => {
                Some((first.clone(), second.clone()))
            }
            _ => None,
        }
    }

    /// The first identifier as the key of an encrypted document is derived from it: empty when there
    /// is none, whatever the second one is.
    pub(crate) fn key_id(&self, pdf: &Pdf) -> Vec<u8> {
        let first = |items: &[Object]| items.first()?.as_string().map(<[u8]>::to_vec);
        let id = match self.dict.get(b"ID") {
            Some(Object::Array(items)) => first(items),
            // As any other object, it would come decrypted.
            Some(Object::Ref(id)) => {
                let items = pdf.xref().get::<HayroArray<'_>>(id.to_hayro());
                items.and_then(|items| string_at_start(items.data()))
            }
            _ => None,
        };
        id.unwrap_or_default()
    }

    /// `/Size`: one more than the highest object number of the file.
    pub(crate) fn size(&self) -> Option<u32> {
        self.dict
            .get(b"Size")
            .and_then(Object::as_i64)
            .and_then(|size| u32::try_from(size).ok())
    }

    pub(crate) fn encrypted(&self) -> bool {
        self.dict.contains_key(b"Encrypt")
    }

    /// `/Encrypt`, as written: a reference, most often.
    pub(crate) fn encrypt(&self) -> Option<&Object> {
        self.dict.get(b"Encrypt")
    }

    /// The `/Encrypt` dictionary as the file writes it. Read as any other object of `pdf`, its
    /// strings would come decrypted, and they never were encrypted.
    pub(crate) fn encrypt_as_written(&self, pdf: &Pdf) -> Option<Dict> {
        match self.encrypt()? {
            Object::Dict(dict) => Some(dict.clone()),
            Object::Ref(id) => {
                let dict = pdf.xref().get::<HayroDict<'_>>(id.to_hayro())?;
                converted(&read_dict(dict.data(), 0)?).ok()
            }
            _ => None,
        }
    }

    /// Whether every object the last section says is in use starts where it says. A section
    /// can be found and name the right catalog while its offsets are wrong: hayro then repairs
    /// silently, and an update appended to it would chain to a broken section.
    ///
    /// Every section of the chain is checked, through `/Prev` and `/XRefStm`: an update chains
    /// to all of them, and a reader that has to repair one of them can read the whole file
    /// differently once the update is there.
    pub(crate) fn is_sound(&self, pdf: &Pdf, limits: &Limits) -> bool {
        let data = pdf.data().as_ref();
        let Some(last) = self.startxref else {
            return false;
        };
        let mut pending = vec![last];
        let mut seen = HashSet::new();
        let mut checked = 0;
        while let Some(offset) = pending.pop() {
            if !seen.insert(offset) {
                continue;
            }
            checked += 1;
            if checked > MAX_SECTIONS {
                return false;
            }
            let Some((kind, dict)) = section_at(data, offset) else {
                return false;
            };
            let entries = match kind {
                XrefKind::Table => table_entries(data, offset),
                XrefKind::Stream => stream_entries(pdf, limits, data, offset, &dict),
            };
            let sound = entries.is_some_and(|entries| {
                entries
                    .iter()
                    .all(|&(number, generation, at)| object_at(data, at, number, generation))
            });
            if !sound {
                return false;
            }
            for key in [&b"Prev"[..], b"XRefStm"] {
                match dict.get(key).map(|value| value.as_i64()) {
                    None => {}
                    Some(Some(next)) if usize::try_from(next).is_ok_and(|n| n < data.len()) => {
                        pending.push(usize::try_from(next).unwrap_or(0));
                    }
                    Some(_) => return false,
                }
            }
        }
        true
    }
}

/// `(number, generation, offset)` of the objects in use of the table at `offset`.
fn table_entries(data: &[u8], offset: usize) -> Option<Vec<(u64, u64, usize)>> {
    let mut at = offset;
    skip_white_space(data, &mut at);
    if !data.get(at..)?.starts_with(b"xref") {
        return None;
    }
    at += b"xref".len();
    let mut entries = Vec::new();
    loop {
        skip_white_space(data, &mut at);
        if data.get(at..)?.starts_with(b"trailer") {
            return Some(entries);
        }
        let first = read_unsigned(data, &mut at)?;
        skip_white_space(data, &mut at);
        let count = read_unsigned(data, &mut at)?;
        for number in first..first.checked_add(count)? {
            skip_white_space(data, &mut at);
            let object_offset = read_unsigned(data, &mut at)?;
            skip_white_space(data, &mut at);
            let generation = read_unsigned(data, &mut at)?;
            skip_white_space(data, &mut at);
            match data.get(at)? {
                b'n' => entries.push((number, generation, usize::try_from(object_offset).ok()?)),
                b'f' => {}
                _ => return None,
            }
            at += 1;
            if entries.len() > MAX_CHECKED_ENTRIES {
                return None;
            }
        }
    }
}

/// `(number, generation, offset)` of the objects in use of the cross-reference stream at
/// `offset` (ISO 32000-1, 7.5.8.3).
fn stream_entries(
    pdf: &Pdf,
    limits: &Limits,
    data: &[u8],
    offset: usize,
    dict: &Dict,
) -> Option<Vec<(u64, u64, usize)>> {
    let mut at = offset;
    skip_white_space(data, &mut at);
    let number = u32::try_from(read_unsigned(data, &mut at)?).ok()?;
    skip_white_space(data, &mut at);
    let generation = u16::try_from(read_unsigned(data, &mut at)?).ok()?;
    let id = ObjId { number, generation };
    let stream = pdf.xref().get::<HayroStream<'_>>(id.to_hayro())?;
    // A section too large to decode is one an update cannot chain to.
    limits.check_stream(&stream).ok()?;
    let decoded = stream.decoded_data().ok()?;

    let widths: Vec<usize> = dict
        .get(b"W")?
        .as_array()?
        .iter()
        .map(|w| {
            w.as_i64()
                .and_then(|w| usize::try_from(w).ok())
                .filter(|w| *w <= 8)
        })
        .collect::<Option<_>>()?;
    let [w_type, w_offset, w_generation] = widths[..] else {
        return None;
    };
    let row = w_type + w_offset + w_generation;
    if row == 0 {
        return None;
    }
    let size = u64::from(
        dict.get(b"Size")
            .and_then(Object::as_i64)
            .and_then(|s| u32::try_from(s).ok())?,
    );
    let index: Vec<u64> = match dict.get(b"Index").and_then(Object::as_array) {
        Some(items) => items
            .iter()
            .map(|i| i.as_i64().and_then(|i| u64::try_from(i).ok()))
            .collect::<Option<_>>()?,
        None => vec![0, size],
    };
    let field = |bytes: &[u8]| {
        bytes
            .iter()
            .fold(0_u64, |acc, b| (acc << 8) | u64::from(*b))
    };

    let mut entries = Vec::new();
    let mut rows = decoded.chunks_exact(row);
    for &[first, count] in index.as_chunks::<2>().0 {
        for number in first..first.checked_add(count)? {
            let bytes = rows.next()?;
            let kind = if w_type == 0 {
                1
            } else {
                field(&bytes[..w_type])
            };
            if kind == 1 {
                let object_offset = field(&bytes[w_type..w_type + w_offset]);
                let generation = field(&bytes[w_type + w_offset..]);
                entries.push((number, generation, usize::try_from(object_offset).ok()?));
                if entries.len() > MAX_CHECKED_ENTRIES {
                    return None;
                }
            }
        }
    }
    Some(entries)
}

/// Whether `N G obj` starts at `at`, white space allowed before.
fn object_at(data: &[u8], mut at: usize, number: u64, generation: u64) -> bool {
    skip_white_space(data, &mut at);
    if read_unsigned(data, &mut at) != Some(number) {
        return false;
    }
    skip_white_space(data, &mut at);
    if read_unsigned(data, &mut at) != Some(generation) {
        return false;
    }
    skip_white_space(data, &mut at);
    data.get(at..).is_some_and(|rest| rest.starts_with(b"obj"))
}

fn skip_white_space(data: &[u8], at: &mut usize) {
    while data
        .get(*at)
        .is_some_and(|b| matches!(b, b' ' | b'\n' | b'\r' | b'\t' | b'\x0c' | b'\0'))
    {
        *at += 1;
    }
}

fn read_unsigned(data: &[u8], at: &mut usize) -> Option<u64> {
    let start = *at;
    let mut value: u64 = 0;
    while let Some(digit) = data.get(*at).filter(|b| b.is_ascii_digit()) {
        value = value
            .checked_mul(10)?
            .checked_add(u64::from(digit - b'0'))?;
        *at += 1;
    }
    (*at > start).then_some(value)
}
