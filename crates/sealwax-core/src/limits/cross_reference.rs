//! What the cross-reference of a file says, read in the order hayro reads it.

use std::collections::{HashMap, HashSet};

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

    /// All the places where objects start, with their numbers.
    pub(super) fn all(&self) -> &[(u32, usize)] {
        &self.starts
    }

    pub(super) fn remove(&mut self, wrong: &HashSet<(u32, usize)>) {
        self.starts.retain(|start| !wrong.contains(start));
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

/// An object in an object stream.
pub(super) struct Held {
    pub(super) number: u32,
    pub(super) container: u32,
    /// Its place among those the object stream holds.
    pub(super) index: usize,
}

/// What the sections read so far say.
pub(super) struct Entries<'d> {
    pub(super) named: Vec<(ObjectIdentifier, usize)>,
    pub(super) held: Vec<Held>,
    /// The trailer of the last section, the first one read.
    pub(super) trailer: Option<Dict<'d>>,
    /// Whether hayro can read all of it: it repairs the file otherwise.
    pub(super) is_whole: bool,
    /// The sections still to read, the next one last.
    pending: Vec<usize>,
    count: u64,
}

impl<'d> Entries<'d> {
    /// To start from where `data` says the last section starts.
    pub(super) fn new(data: &[u8]) -> Self {
        let pending: Vec<_> = last_section(data).into_iter().collect();
        Self {
            named: Vec::new(),
            held: Vec::new(),
            trailer: None,
            is_whole: !pending.is_empty(),
            pending,
            count: 0,
        }
    }

    pub(super) fn next_section(&mut self) -> Option<usize> {
        self.pending.pop()
    }

    /// Where the objects are.
    pub(super) fn objects(&self) -> Objects {
        let starts = self.named.iter().map(|(id, at)| (id.obj_number, *at));
        Objects {
            starts: starts.collect(),
            held: self.held.iter().map(|held| held.number).collect(),
        }
        .sorted()
    }

    /// Those said to be object streams.
    pub(super) fn containers(&self) -> Containers {
        let mut containers = Containers::new();
        for held in &self.held {
            *containers.entry(held.container).or_default() += 1;
        }
        containers
    }

    /// Read next the section `dict`, a trailer, names in `key`.
    pub(super) fn follow(&mut self, dict: &Dict<'d>, key: &[u8]) {
        if let Some(section) = dict.get::<i32>(key) {
            match usize::try_from(section) {
                Ok(section) => self.pending.push(section),
                Err(_) => self.is_whole = false,
            }
        }
    }

    fn counted(&mut self) -> Result<()> {
        self.count += 1;
        if self.count > MAX_ENTRIES {
            return Err(exceeded("cross-reference entries"));
        }
        Ok(())
    }

    /// Read the rows of cross-reference stream `section`, up to what hayro cannot read.
    pub(super) fn rows(&mut self, section: &Stream<'d>, size: u32, widths: [u8; 3]) -> Result<()> {
        self.is_whole &= self.all_rows(section, size, widths)?.is_some();
        Ok(())
    }

    fn all_rows(&mut self, section: &Stream<'d>, size: u32, widths: [u8; 3]) -> Result<Option<()>> {
        if !(1..=8).contains(&widths[1]) {
            return Ok(None);
        }
        let Ok(data) = section.decoded_data() else {
            return Ok(None);
        };
        let mut rows = Reader::new(&data);
        let ranges = match section.dict().get::<Array<'_>>(b"Index") {
            Some(index) => index.iter::<(u32, u32)>().collect(),
            None => vec![(0, size)],
        };
        for (first, count) in ranges {
            for index in 0..count {
                let row = row(&mut rows, widths);
                let (Some((kind, second, third)), Some(number)) = (row, first.checked_add(index))
                else {
                    return Ok(None);
                };
                match kind {
                    0 => continue,
                    1 => {
                        let id = ObjectIdentifier::new(number, third.cast_signed());
                        self.named
                            .extend(usize::try_from(second).map(|at| (id, at)));
                    }
                    _ => self.held.push(Held {
                        number,
                        container: second,
                        index: usize::try_from(third).unwrap_or(usize::MAX),
                    }),
                }
                self.counted()?;
            }
        }
        Ok(Some(()))
    }

    /// Read the cross-reference table at `reader`, up to what hayro cannot read: its trailer
    /// first, past as many entries as it says it has, and the sections that one names.
    pub(super) fn table(&mut self, reader: &mut Reader<'d>) -> Result<()> {
        self.is_whole &= self.whole_table(reader)?.is_some();
        Ok(())
    }

    fn whole_table(&mut self, reader: &mut Reader<'d>) -> Result<Option<()>> {
        let mut entries = reader.clone();
        let Some(trailer) = trailer(reader) else {
            return Ok(None);
        };
        self.follow(&trailer, b"XRefStm");
        self.follow(&trailer, b"Prev");
        self.trailer.get_or_insert(trailer);
        entries.forward_tag(b"xref");
        while let Some((first, count)) = subsection(&mut entries) {
            let Some(end) = first.checked_add(count) else {
                return Ok(None);
            };
            for number in first..end {
                let entry = entries.read_bytes(ENTRY).and_then(entry);
                let Some((at, generation, is_used)) = entry else {
                    return Ok(None);
                };
                if is_used {
                    let id = ObjectIdentifier::new(number, generation);
                    self.named.push((id, at));
                    self.counted()?;
                }
            }
        }
        Ok(Some(()))
    }
}

/// The bytes of an entry of a table.
const ENTRY: usize = 20;

/// The trailer of the table at `reader`.
fn trailer<'d>(reader: &mut Reader<'d>) -> Option<Dict<'d>> {
    reader.forward_tag(b"xref")?;
    while let Some((_, count)) = subsection(reader) {
        let size = usize::try_from(count).ok()?.checked_mul(ENTRY)?;
        reader.jump(reader.offset().checked_add(size)?);
    }
    reader.skip_white_spaces();
    reader.forward_tag(b"trailer")?;
    reader.skip_white_spaces();
    reader.read_with_context::<Dict<'d>>(&ReaderContext::dummy())
}

/// Where the object of `entry`, one of a table, starts, its generation, and whether it is in use.
fn entry(entry: &[u8]) -> Option<(usize, i32, bool)> {
    let digits = |range| str::from_utf8(entry.get(range)?).ok();
    let number = |digits: &str| {
        let all = digits.bytes().all(|byte| byte.is_ascii_digit());
        all.then(|| digits.parse::<u32>().ok()).flatten()
    };
    let at = usize::try_from(number(digits(0..10)?)?).ok()?;
    let generation = i32::try_from(number(digits(11..16)?)?).ok()?;
    Some((at, generation, entry.get(17) == Some(&b'n')))
}

/// Where the last section is said to start, by the last `startxref` of `data`, wherever it is.
pub(crate) fn last_section(data: &[u8]) -> Option<usize> {
    let keyword = b"startxref";
    let mut reader = Reader::new(data);
    reader.jump(memchr::memmem::rfind(data, keyword)? + keyword.len());
    reader.skip_white_spaces_and_comments();
    usize::try_from(reader.read_without_context::<i32>()?).ok()
}

/// The first object of a part of a table, and how many it has. Without both, `reader` stays where
/// it is.
fn subsection(reader: &mut Reader<'_>) -> Option<(u32, u32)> {
    let mut header = reader.clone();
    header.skip_white_spaces();
    let first = header.read_without_context::<u32>()?;
    header.skip_white_spaces();
    let count = header.read_without_context::<u32>()?;
    header.skip_white_spaces();
    reader.jump(header.offset());
    Some((first, count))
}

/// The kind and the two other fields of the next row of a cross-reference stream. The kind takes a
/// byte for hayro, whatever its width.
fn row(rows: &mut Reader<'_>, [kind, second, third]: [u8; 3]) -> Option<(u8, u32, u32)> {
    let kind = if kind == 0 { 1 } else { rows.read_byte()? };
    let second = rows.read_bytes(usize::from(second))?;
    let third = rows.read_bytes(usize::from(third))?;
    match kind {
        0 => Some((0, 0, 0)),
        1 | 2 => {
            let third = if third.is_empty() { 0 } else { field(third)? };
            Some((kind, field(second)?, third))
        }
        _ => None,
    }
}

/// The value of a field, of a width hayro reads.
fn field(bytes: &[u8]) -> Option<u32> {
    if !matches!(bytes.len(), 1..=4 | 8) {
        return None;
    }
    let value = bytes
        .iter()
        .fold(0_u64, |value, byte| (value << 8) | u64::from(*byte));
    u32::try_from(value).ok()
}
