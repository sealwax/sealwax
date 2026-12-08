//! What the cross-reference of a file says, read in the order hayro reads it.

use std::collections::HashMap;

use hayro_syntax::object::{Array, Dict, Number, ObjectIdentifier, Stream};
use hayro_syntax::reader::{Reader, ReaderContext, ReaderExt as _};

use super::exceeded;
use super::work::Work;
use crate::error::Result;

/// The objects in use all sections may name together: the most a document may have is 8,388,607.
/// hayro keeps each, and a section of 256 MB could name as many objects as it has bytes.
pub(super) const MAX_ENTRIES: u64 = 1 << 23;

/// The numbers of object streams, with how many objects are said to be in each.
pub(super) type Containers = HashMap<u32, u64>;

/// Where objects start, by number.
#[derive(Default)]
pub(super) struct Objects {
    starts: Vec<(u32, usize)>,
    /// The objects held by an object stream, which may be read there instead.
    held: Vec<u32>,
}

impl Objects {
    /// Add other places where objects start.
    pub(super) fn add(&mut self, starts: impl IntoIterator<Item = (u32, usize)>) {
        self.starts.extend(starts);
        self.starts.sort_unstable();
        self.starts.dedup();
    }

    fn sorted(mut self) -> Self {
        self.starts.sort_unstable();
        self.starts.dedup();
        self.held.sort_unstable();
        self
    }

    /// The places where object `number` starts: several sections may name it.
    pub(super) fn starts_of(&self, number: u32) -> &[(u32, usize)] {
        let from = self.starts.partition_point(|(at, _)| *at < number);
        let to = self.starts.partition_point(|(at, _)| *at <= number);
        self.starts.get(from..to).unwrap_or_default()
    }

    /// The largest number object `number` may be, if it is one that can be read.
    pub(super) fn number(
        &self,
        data: &[u8],
        number: u32,
        work: &mut Work<'_>,
    ) -> Result<Option<usize>> {
        let mut largest = None;
        if self.held.binary_search(&number).is_ok() {
            return Ok(None);
        }
        for (_, start) in self.starts_of(number) {
            let mut reader = Reader::new(data);
            reader.jump(*start);
            let value = match reader.read_without_context::<ObjectIdentifier>() {
                Some(_) => {
                    reader.skip_white_spaces_and_comments();
                    reader.read_without_context::<Number>()
                }
                None => None,
            };
            work.read(reader.offset().saturating_sub(*start))?;
            match value.map(|value| value.as_f64()) {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                Some(value) if value >= 0.0 => largest = largest.max(Some(value as usize)),
                _ => return Ok(None),
            }
        }
        Ok(largest)
    }
}

/// What the sections read so far say.
#[derive(Default)]
pub(super) struct Entries {
    objects: Objects,
    containers: Containers,
    /// The sections still to read, the next one last.
    pending: Vec<usize>,
    count: u64,
}

impl Entries {
    /// To start from where `data` says the last section starts.
    pub(super) fn new(data: &[u8]) -> Self {
        Self {
            pending: last_section(data).into_iter().collect(),
            ..Self::default()
        }
    }

    pub(super) fn next_section(&mut self) -> Option<usize> {
        self.pending.pop()
    }

    /// The objects, and those said to be object streams.
    pub(super) fn read(self) -> (Objects, Containers) {
        (self.objects.sorted(), self.containers)
    }

    /// Read next the section `dict` names in `key`.
    pub(super) fn follow(&mut self, dict: &Dict<'_>, key: &[u8]) {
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

    /// Read the rows of cross-reference stream `section`, up to what hayro cannot read.
    pub(super) fn rows(&mut self, section: &Stream<'_>, size: u32, widths: [u8; 3]) -> Result<()> {
        let Ok(data) = section.decoded_data() else {
            return Ok(());
        };
        let mut rows = Reader::new(&data);
        let ranges = match section.dict().get::<Array<'_>>(b"Index") {
            Some(index) => index.iter::<(u32, u32)>().collect(),
            None => vec![(0, size)],
        };
        for (first, count) in ranges {
            for index in 0..count {
                let row = row(&mut rows, widths);
                let (Some((kind, field)), Some(number)) = (row, first.checked_add(index)) else {
                    return Ok(());
                };
                match kind {
                    0 => continue,
                    1 => self
                        .objects
                        .starts
                        .extend(usize::try_from(field).map(|at| (number, at))),
                    _ => {
                        self.objects.held.push(number);
                        *self.containers.entry(field).or_default() += 1;
                    }
                }
                self.counted()?;
            }
        }
        Ok(())
    }

    /// Read the cross-reference table at `reader`, up to what hayro cannot read: its trailer
    /// first, past as many entries as it says it has, and the sections that one names.
    pub(super) fn table(&mut self, reader: &mut Reader<'_>) -> Result<()> {
        const ENTRY: usize = 20;
        if reader.forward_tag(b"xref").is_none() {
            return Ok(());
        }
        let mut entries = reader.clone();
        while let Some((_, count)) = subsection(reader) {
            let size = usize::try_from(count)
                .ok()
                .and_then(|count| count.checked_mul(ENTRY));
            let Some(end) = size.and_then(|size| size.checked_add(reader.offset())) else {
                return Ok(());
            };
            reader.jump(end);
        }
        reader.skip_white_spaces();
        if reader.forward_tag(b"trailer").is_none() {
            return Ok(());
        }
        reader.skip_white_spaces();
        let Some(trailer) = reader.read_with_context::<Dict<'_>>(&ReaderContext::dummy()) else {
            return Ok(());
        };
        self.follow(&trailer, b"XRefStm");
        self.follow(&trailer, b"Prev");
        while let Some((first, count)) = subsection(&mut entries) {
            if first.checked_add(count).is_none() {
                return Ok(());
            }
            for number in first..first + count {
                let Some(entry) = entries.read_bytes(ENTRY) else {
                    return Ok(());
                };
                if entry.get(17) == Some(&b'n') {
                    let at = entry.get(..10).and_then(|at| str::from_utf8(at).ok());
                    let at = at.and_then(|at| at.parse().ok());
                    self.objects.starts.extend(at.map(|at: usize| (number, at)));
                    self.counted()?;
                }
            }
        }
        Ok(())
    }
}

/// Where the last section is said to start.
fn last_section(data: &[u8]) -> Option<usize> {
    let keyword = b"startxref";
    let mut reader = Reader::new(data);
    reader.jump(memchr::memmem::rfind(data, keyword)? + keyword.len());
    reader.skip_white_spaces_and_comments();
    usize::try_from(reader.read_without_context::<i32>()?).ok()
}

/// The first object of a part of a table, and how many it has.
fn subsection(reader: &mut Reader<'_>) -> Option<(u32, u32)> {
    reader.skip_white_spaces();
    let first = reader.read_without_context::<u32>()?;
    reader.skip_white_spaces();
    let count = reader.read_without_context::<u32>()?;
    reader.skip_white_spaces();
    Some((first, count))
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
