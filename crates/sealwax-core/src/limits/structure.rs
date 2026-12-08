//! The streams hayro decodes whole as it opens a document, bounded before it does: the
//! cross-reference streams, and the object streams, which hold other objects.
//!
//! hayro takes for an object stream any stream the cross-reference names as one, whatever its
//! dictionary says. When the cross-reference is wrong, at any time later too, it reads the file
//! from start to end, takes those whose `/Type` says so, and finds those already named where they
//! really are. Both are followed here as it does.

use std::collections::HashSet;

use hayro_syntax::Filter;
use hayro_syntax::object::{Dict, MaybeRef, Object, ObjectIdentifier, Stream};
use hayro_syntax::reader::{Reader, ReaderContext, ReaderExt as _};

use super::cross_reference::{Entries, MAX_ENTRIES, Objects};
use super::repair;
use super::work::{Work, as_u64, read_in_vain};
use super::{Limits, exceeded};
use crate::error::Result;

/// The sections of a cross-reference hayro follows.
const MAX_SECTIONS: usize = 256;
/// The bytes hayro may decode looking for the trailer of a damaged file: for each, it decodes
/// again the object stream with the catalog.
const MAX_TRAILER_BYTES: u64 = 1 << 31;

/// Check that the streams hayro decodes whole to open the document in `data` decode, together
/// and at every stage of their filters, to at most [`Limits::max_stream_bytes`].
///
/// The object streams of an encrypted document are not checked: they would have to be decrypted.
pub(crate) fn check_structure_streams(data: &[u8], limits: &Limits) -> Result<()> {
    let mut structure = Structure {
        data,
        limits,
        work: Work::new(data.len(), limits),
        total: 0,
        largest: 0,
        members: 0,
        checked: HashSet::new(),
    };
    let (mut objects, mut containers) = structure.cross_reference()?;
    if containers.is_empty() && !has_name(data, b"ObjStm") {
        return Ok(());
    }
    let found = repair::scan(data, &mut structure.work)?;
    objects.add(found.objects);
    containers.extend(found.containers);
    for start in &found.typed {
        structure.object_stream(*start, &objects)?;
    }
    structure.containers(&objects, &containers)?;
    if found.trailers.saturating_mul(structure.largest) > MAX_TRAILER_BYTES {
        return Err(exceeded("trailers"));
    }
    Ok(())
}

struct Structure<'d> {
    data: &'d [u8],
    limits: &'d Limits,
    work: Work<'d>,
    /// What the streams checked decode to together, and the largest of them.
    total: u64,
    largest: u64,
    /// The objects the object streams hold: hayro keeps where each is.
    members: u64,
    /// Where the objects and the dictionaries of the object streams checked start.
    checked: HashSet<usize>,
}

impl<'d> Structure<'d> {
    /// Check the streams of the cross-reference `startxref` leads to. Returns the objects it names,
    /// and the numbers of those it says are object streams.
    fn cross_reference(&mut self) -> Result<(Objects, HashSet<u32>)> {
        let mut entries = Entries::new(self.data);
        let mut visited = HashSet::new();
        while let Some(at) = entries.next_section() {
            if !visited.insert(at) {
                continue;
            }
            if visited.len() > MAX_SECTIONS {
                break;
            }
            self.limits.check_time()?;
            let mut reader = Reader::new(self.data);
            reader.jump(at);
            reader.skip_white_spaces_and_comments();
            let mut object = reader.clone();
            if object.read_without_context::<ObjectIdentifier>().is_none() {
                entries.table(&mut reader)?;
            } else if let Some(section) = self.stream_at(&mut object)? {
                self.section(&section, &mut entries)?;
            }
        }
        Ok(entries.read())
    }

    /// Check and read cross-reference stream `section`.
    fn section(&mut self, section: &Stream<'d>, entries: &mut Entries) -> Result<()> {
        let dict = section.dict();
        entries.follow(dict, b"Prev");
        // Without these, hayro does not decode it.
        let (Some(size), Some(widths)) = (dict.get::<u32>(b"Size"), dict.get::<[u8; 3]>(b"W"))
        else {
            return Ok(());
        };
        self.count(section, &Objects::default())?;
        entries.rows(section, size, widths)
    }

    /// Check those of `objects` whose number is in `containers`, object streams if they are
    /// streams.
    fn containers(&mut self, objects: &Objects, containers: &HashSet<u32>) -> Result<()> {
        for number in containers {
            for (_, start) in objects.starts_of(*number) {
                self.work.read(0)?;
                // Many entries may lead to one object.
                if !self.checked.insert(*start) {
                    continue;
                }
                let mut reader = Reader::new(self.data);
                reader.jump(*start);
                if reader.read_without_context::<ObjectIdentifier>().is_some() {
                    reader.skip_white_spaces_and_comments();
                    self.work.read(reader.offset().saturating_sub(*start))?;
                    self.object_stream(reader.offset(), objects)?;
                }
            }
        }
        Ok(())
    }

    /// Check the object stream whose dictionary starts at `start`.
    fn object_stream(&mut self, start: usize, objects: &Objects) -> Result<()> {
        if !self.checked.insert(start) {
            return Ok(());
        }
        let mut reader = Reader::new(self.data);
        reader.jump(start);
        let Some(stream) = self.stream_at(&mut reader)? else {
            return Ok(());
        };
        let counted = self.count(&stream, objects)?;
        // Two numbers and what separates them, for each object, before the first one.
        let number = |key: &[u8]| stream.dict().get::<usize>(key).map_or(u64::MAX, as_u64);
        let most = number(b"First").min(counted) / 4;
        self.members = self.members.saturating_add(number(b"N").min(most));
        if self.members > MAX_ENTRIES {
            return Err(exceeded("objects in object streams"));
        }
        Ok(())
    }

    /// The stream whose dictionary comes next.
    fn stream_at(&mut self, reader: &mut Reader<'d>) -> Result<Option<Stream<'d>>> {
        reader.skip_white_spaces_and_comments();
        let start = reader.offset();
        let stream = reader.read_indirect::<Stream<'d>>(&ReaderContext::dummy());
        self.work.read(match stream {
            Some(_) => reader.offset().saturating_sub(start),
            None => read_in_vain(reader),
        })?;
        Ok(stream)
    }

    /// Count what `stream` decodes to.
    fn count(&mut self, stream: &Stream<'d>, objects: &Objects) -> Result<u64> {
        self.limits.check_time()?;
        // What another object says cannot be read yet, and no writer does it for the filters.
        let filters: [&[u8]; 4] = [b"F", b"Filter", b"DP", b"DecodeParms"];
        if filters.iter().any(|key| has_reference(stream.dict(), key)) {
            return Err(exceeded("max_stream_bytes"));
        }
        // hayro decodes no image here.
        let image = |filter: &Filter| {
            matches!(
                filter,
                Filter::DctDecode
                    | Filter::JpxDecode
                    | Filter::Jbig2Decode
                    | Filter::CcittFaxDecode
            )
        };
        if stream.filters().iter().any(image) {
            return Ok(0);
        }
        let raw = stream.raw_data();
        let data = self.longest(stream, &raw, objects)?;
        let left = self.limits.max_stream_bytes.saturating_sub(self.total);
        let counted = self.limits.count_data(stream, data, left)?;
        self.total = self.total.saturating_add(counted);
        self.largest = self.largest.max(counted);
        Ok(counted)
    }

    /// The most `stream`, read as `raw` up to the first `endstream`, may hold when another object
    /// gives its length: all the rest of the file if that one cannot be read yet.
    fn longest<'b>(
        &mut self,
        stream: &Stream<'d>,
        raw: &'b [u8],
        objects: &Objects,
    ) -> Result<&'b [u8]>
    where
        'd: 'b,
    {
        let Some(MaybeRef::Ref(length)) = stream.dict().get_raw::<Object<'_>>(b"Length") else {
            return Ok(raw);
        };
        let start = raw.as_ptr().addr();
        let start = start.saturating_sub(self.data.as_ptr().addr());
        let length = objects.number(self.data, length.obj_number, &mut self.work)?;
        let length = length.unwrap_or(usize::MAX).max(raw.len());
        let end = start.saturating_add(length).min(self.data.len());
        Ok(self.data.get(start..end).unwrap_or(raw))
    }
}

/// Whether entry `key` of `dict` is, or holds, a reference to another object.
fn has_reference(dict: &Dict<'_>, key: &[u8]) -> bool {
    let mut pending: Vec<_> = dict.get_raw::<Object<'_>>(key).into_iter().collect();
    while let Some(value) = pending.pop() {
        match value {
            MaybeRef::Ref(_) => return true,
            MaybeRef::NotRef(Object::Array(items)) => pending.extend(items.raw_iter()),
            MaybeRef::NotRef(Object::Dict(dict)) => {
                pending.extend(dict.entries().map(|(_, value)| value));
            }
            MaybeRef::NotRef(_) => {}
        }
    }
    false
}

/// Whether `name` is somewhere in `data`, its characters written as such or as `#` and their code.
fn has_name(data: &[u8], name: &[u8]) -> bool {
    if memchr::memmem::find(data, name).is_some() {
        return true;
    }
    // Where its first code is, what comes before is written as such.
    memchr::memchr_iter(b'#', data).any(|code| {
        (0..name.len()).any(|plain| {
            let start = code.checked_sub(plain + 1);
            start.is_some_and(|start| {
                data.get(start) == Some(&b'/')
                    && data.get(start + 1..code) == name.get(..plain)
                    && is_name(data.get(start + 1..).unwrap_or_default(), name)
            })
        })
    })
}

/// Whether `data` start with `name`.
fn is_name(mut data: &[u8], name: &[u8]) -> bool {
    name.iter().all(|expected| {
        let (byte, rest) = match data {
            [b'#', high, low, rest @ ..] => {
                let digit = |byte: &u8| char::from(*byte).to_digit(16);
                let code = digit(high).zip(digit(low)).map(|(h, l)| h * 16 + l);
                (code.and_then(|code| u8::try_from(code).ok()), rest)
            }
            [byte, rest @ ..] => (Some(*byte), rest),
            [] => (None, data),
        };
        data = rest;
        byte == Some(*expected)
    })
}
