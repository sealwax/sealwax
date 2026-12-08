//! The streams hayro decodes whole as it opens a document, bounded before it does: the
//! cross-reference streams, and the object streams, which hold other objects.
//!
//! hayro takes for an object stream any stream the cross-reference names as one, whatever its
//! dictionary says. When the cross-reference is wrong, at any time later too, it reads the file
//! from start to end and takes those whose `/Type` says so. Both are followed here as it does.

use std::collections::{HashMap, HashSet};

use hayro_syntax::Filter;
use hayro_syntax::object::{Array, Dict, MaybeRef, Name, Object, ObjectIdentifier, Stream};
use hayro_syntax::reader::{Reader, ReaderContext, ReaderExt as _};

use super::{Limits, exceeded};
use crate::error::Result;

/// The sections of a cross-reference hayro follows.
const MAX_SECTIONS: usize = 256;
/// The objects in use all sections may name together: the most a document may have is 8,388,607.
/// hayro keeps each, and a section of 256 MB could name as many objects as it has bytes.
const MAX_ENTRIES: usize = 1 << 23;
/// The bytes hayro may decode looking for the trailer of a damaged file: for each, it decodes
/// again the object stream with the catalog.
const MAX_TRAILER_BYTES: u64 = 1 << 32;

/// Check that the streams hayro decodes whole to open the document in `data` decode, together
/// and at every stage of their filters, to at most [`Limits::max_stream_bytes`].
///
/// The object streams of an encrypted document are not checked: they would have to be decrypted.
pub(crate) fn check_structure_streams(data: &[u8], limits: &Limits) -> Result<()> {
    let mut structure = Structure {
        data,
        limits,
        total: 0,
        largest: 0,
        checked: HashSet::new(),
    };
    structure.cross_reference()?;
    if has_name(data, b"ObjStm") {
        structure.repaired()?;
    }
    Ok(())
}

struct Structure<'d> {
    data: &'d [u8],
    limits: &'d Limits,
    /// What the streams checked decode to together, and the largest of them.
    total: u64,
    largest: u64,
    /// Where the data of the object streams checked start.
    checked: HashSet<usize>,
}

/// What the sections of a cross-reference say.
#[derive(Default)]
struct Entries {
    /// Objects by number, with where each starts.
    objects: Vec<(u32, usize)>,
    /// The numbers of the object streams.
    containers: HashSet<u32>,
    /// The sections still to read.
    pending: Vec<usize>,
    count: usize,
}

impl Entries {
    /// Add the section `dict` names in `key`.
    fn follow(&mut self, dict: &Dict<'_>, key: &[u8]) {
        let section = dict.get::<i32>(key).map(usize::try_from);
        self.pending
            .extend(section.and_then(std::result::Result::ok));
    }

    fn counted(&mut self) -> Result<()> {
        self.count += 1;
        if self.count > MAX_ENTRIES {
            return Err(exceeded("cross-reference entries"));
        }
        Ok(())
    }
}

impl<'d> Structure<'d> {
    /// Check the streams of the cross-reference `startxref` leads to, and the object streams it
    /// names.
    fn cross_reference(&mut self) -> Result<()> {
        let mut entries = Entries::default();
        entries.pending.extend(last_section(self.data));
        let mut visited = HashSet::new();
        while let Some(at) = entries.pending.pop() {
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
            if object.read_without_context::<ObjectIdentifier>().is_some() {
                if let Some(section) = stream_at(&mut object) {
                    self.stream_section(&section, &mut entries)?;
                }
            } else {
                table_section(&mut reader, &mut entries)?;
            }
        }
        for (number, at) in &entries.objects {
            if entries.containers.contains(number) {
                self.container(*at)?;
            }
        }
        Ok(())
    }

    /// Check and read the cross-reference stream `section`, up to what hayro cannot read.
    fn stream_section(&mut self, section: &Stream<'d>, entries: &mut Entries) -> Result<()> {
        let dict = section.dict();
        entries.follow(dict, b"Prev");
        // Without these, hayro does not decode it.
        let (Some(size), Some(widths)) = (dict.get::<u32>(b"Size"), dict.get::<[u8; 3]>(b"W"))
        else {
            return Ok(());
        };
        self.count(section)?;
        let Ok(data) = section.decoded_data() else {
            return Ok(());
        };
        let mut rows = Reader::new(&data);
        let ranges = match dict.get::<Array<'_>>(b"Index") {
            Some(index) => index.iter::<(u32, u32)>().collect(),
            None => vec![(0, size)],
        };
        for (first, count) in ranges {
            for number in first..first.saturating_add(count) {
                let Some((kind, field)) = row(&mut rows, widths) else {
                    return Ok(());
                };
                match kind {
                    0 => continue,
                    1 => entries
                        .objects
                        .extend(usize::try_from(field).map(|at| (number, at))),
                    _ => {
                        entries.containers.insert(field);
                    }
                }
                entries.counted()?;
            }
        }
        Ok(())
    }

    /// Check the object streams hayro finds when it reads the whole file.
    fn repaired(&mut self) -> Result<()> {
        let ctx = ReaderContext::dummy();
        let mut reader = Reader::new(self.data);
        let mut objects = HashMap::new();
        let mut containers = HashSet::new();
        let (mut last, mut trailers, mut tokens) = (None, 0_u64, 0_u32);
        while let Some(byte) = reader.peek_byte() {
            tokens = tokens.wrapping_add(1);
            if tokens.is_multiple_of(4096) {
                self.limits.check_time()?;
            }
            let at = reader.offset();
            if byte.is_ascii_digit() {
                if let Some(id) = reader.read_without_context::<ObjectIdentifier>() {
                    let mut object = reader.clone();
                    object.skip_white_spaces_and_comments();
                    if object.skip::<Object<'_>>(false).is_some() {
                        // An object stream has generation 0.
                        if id.gen_number == 0 {
                            objects.insert(id.obj_number, at);
                        }
                        last = Some(id.obj_number);
                    }
                    continue;
                }
            } else if let Some(dict) = reader.read_with_context::<Dict<'_>>(&ctx) {
                trailers += u64::from(dict.contains_key(b"Root"));
                if dict.get::<Name<'_>>(b"Type").as_deref() == Some(b"ObjStm") {
                    let mut stream = Reader::new(self.data);
                    stream.jump(at);
                    if let Some(stream) = stream_at(&mut stream) {
                        self.object_stream(&stream)?;
                        // The objects it holds are then looked for in the last object read,
                        // which may be another one.
                        containers.extend(last);
                    }
                }
                continue;
            }
            reader.forward_while(|byte| !is_white_space(byte));
            if reader.offset() == at {
                reader.forward();
            }
        }
        for at in containers.iter().filter_map(|number| objects.get(number)) {
            self.container(*at)?;
        }
        if trailers.saturating_mul(self.largest) > MAX_TRAILER_BYTES {
            return Err(exceeded("trailers"));
        }
        Ok(())
    }

    /// Check the object that starts at `at`, an object stream if it is a stream.
    fn container(&mut self, at: usize) -> Result<()> {
        let mut reader = Reader::new(self.data);
        reader.jump(at);
        if reader.read_without_context::<ObjectIdentifier>().is_none() {
            return Ok(());
        }
        match stream_at(&mut reader) {
            Some(stream) => self.object_stream(&stream),
            None => Ok(()),
        }
    }

    fn object_stream(&mut self, stream: &Stream<'d>) -> Result<()> {
        if self.checked.insert(self.start_of(stream)) {
            self.count(stream)?;
        }
        Ok(())
    }

    /// Where the data of `stream` start.
    fn start_of(&self, stream: &Stream<'d>) -> usize {
        let data = stream.raw_data().as_ptr().addr();
        data.saturating_sub(self.data.as_ptr().addr())
    }

    /// Count what `stream` decodes to.
    fn count(&mut self, stream: &Stream<'d>) -> Result<()> {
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
            return Ok(());
        }
        self.limits.check_time()?;
        let dict = stream.dict();
        // What another object says cannot be read yet: no writer does it for the filters, and the
        // length does not matter to them, which end by themselves.
        let filters: [&[u8]; 4] = [b"F", b"Filter", b"DP", b"DecodeParms"];
        if filters.iter().any(|key| has_reference(dict, key)) {
            return Err(exceeded("max_stream_bytes"));
        }
        let raw = stream.raw_data();
        let data = if has_reference(dict, b"Length") {
            self.data.get(self.start_of(stream)..).unwrap_or(&raw)
        } else {
            &raw
        };
        let left = self.limits.max_stream_bytes.saturating_sub(self.total);
        let counted = self.limits.count_data(stream, data, left)?;
        self.total = self.total.saturating_add(counted);
        self.largest = self.largest.max(counted);
        Ok(())
    }
}

/// Where the last section of the cross-reference is said to start.
fn last_section(data: &[u8]) -> Option<usize> {
    let keyword = b"startxref";
    let mut reader = Reader::new(data);
    reader.jump(memchr::memmem::rfind(data, keyword)? + keyword.len());
    reader.skip_white_spaces_and_comments();
    usize::try_from(reader.read_without_context::<i32>()?).ok()
}

/// The stream whose dictionary comes next.
fn stream_at<'d>(reader: &mut Reader<'d>) -> Option<Stream<'d>> {
    reader.skip_white_spaces_and_comments();
    reader.read_indirect::<Stream<'d>>(&ReaderContext::dummy())
}

/// The kind and the second field of the next row of a cross-reference stream. The kind takes a
/// byte for hayro, whatever its width.
fn row(rows: &mut Reader<'_>, [kind, second, third]: [u8; 3]) -> Option<(u8, u32)> {
    let kind = if kind == 0 { 1 } else { rows.read_byte()? };
    let field = rows.read_bytes(usize::from(second))?;
    rows.skip_bytes(usize::from(third))?;
    if field.is_empty() || field.len() > 8 || kind > 2 {
        return None;
    }
    let value = field
        .iter()
        .fold(0_u64, |value, byte| (value << 8) | u64::from(*byte));
    match kind {
        0 => Some((0, 0)),
        _ => Some((kind, u32::try_from(value).ok()?)),
    }
}

/// Read the cross-reference table at `reader`, up to what hayro cannot read.
fn table_section(reader: &mut Reader<'_>, entries: &mut Entries) -> Result<()> {
    const ENTRY: usize = 20;
    if reader.forward_tag(b"xref").is_none() {
        return Ok(());
    }
    loop {
        reader.skip_white_spaces();
        let Some(first) = reader.read_without_context::<u32>() else {
            break;
        };
        reader.skip_white_spaces();
        let Some(count) = reader.read_without_context::<u32>() else {
            return Ok(());
        };
        reader.skip_white_spaces();
        for number in first..first.saturating_add(count) {
            let Some(entry) = reader.read_bytes(ENTRY) else {
                return Ok(());
            };
            if entry.get(17) == Some(&b'n') {
                let at = entry.get(..10).and_then(|at| str::from_utf8(at).ok());
                let at = at.and_then(|at| at.parse().ok());
                entries.objects.extend(at.map(|at: usize| (number, at)));
                entries.counted()?;
            }
        }
    }
    if reader.forward_tag(b"trailer").is_some() {
        reader.skip_white_spaces();
        if let Some(trailer) = reader.read_with_context::<Dict<'_>>(&ReaderContext::dummy()) {
            entries.follow(&trailer, b"Prev");
            entries.follow(&trailer, b"XRefStm");
        }
    }
    Ok(())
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

fn is_white_space(byte: u8) -> bool {
    matches!(byte, b'\0' | b'\t' | b'\n' | b'\x0c' | b'\r' | b' ')
}
