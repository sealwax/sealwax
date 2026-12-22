//! The streams hayro decodes whole as it opens a document, bounded before it does: the
//! cross-reference streams, and the object streams, which hold other objects.
//!
//! hayro takes for an object stream any stream the cross-reference names as one, whatever its
//! dictionary says. When the cross-reference is wrong, at any time later too, it reads the file
//! from start to end, takes those whose `/Type` says so, and finds those already named where they
//! really are. Both are followed here as it does, the second only when the cross-reference is wrong.

use std::collections::{HashMap, HashSet};

use hayro_syntax::Filter;
use hayro_syntax::object::{Dict, MaybeRef, Object, ObjectIdentifier, Stream};
use hayro_syntax::reader::{Reader, ReaderContext, ReaderExt as _};

use super::cross_reference::{Containers, Entries, MAX_ENTRIES, Objects, last_section};
use super::opening::Encryption;
use super::repair::{self, Found};
use super::sound::reference;
use super::work::{Work, as_u64, read_in_vain};
use super::{Limits, exceeded};
use crate::error::{Error, Result};

/// The sections of a cross-reference hayro follows.
const MAX_SECTIONS: usize = 256;
/// The bytes hayro may decode again and again.
pub(super) const MAX_AGAIN: u64 = 1 << 31;
/// How many times an object of an object stream may be looked for, at least.
const FEWEST_USES: u64 = 1 << 11;

/// Check that the streams hayro decodes whole to open the document in `data` decode, together
/// and at every stage of their filters, to at most [`Limits::max_stream_bytes`].
///
/// Those of an encrypted document are read as they are written: [`Facts`] are what decrypting them
/// takes. None without a bound.
pub(super) fn check_structure_streams(data: &[u8], limits: &Limits) -> Result<Option<Facts>> {
    if !limits.bound_opening() {
        return Ok(None);
    }
    let mut structure = Structure::new(data, limits);
    let entries = structure.cross_reference()?;
    let found = if structure.is_sound(&entries)? {
        None
    } else {
        Some(structure.repaired(&entries)?)
    };
    structure.facts(&entries, found).map(Some)
}

/// Whether hayro finds all it looks for from the last section of `data`, which nothing bounds: see
/// [`Facts::is_sound`].
///
/// # Errors
/// [`crate::Error::Timeout`].
pub(super) fn starts_from_last_section(data: &[u8], limits: &Limits) -> Result<bool> {
    let mut structure = Structure::new(data, limits);
    let entries = structure.cross_reference();
    match entries.and_then(|entries| structure.is_sound(&entries)) {
        Err(Error::Timeout) => Err(Error::Timeout),
        is_sound => Ok(is_sound.unwrap_or(false)),
    }
}

/// What is known of a document before it is opened.
pub(super) struct Facts {
    /// The catalogs hayro may start from.
    pub(super) catalogs: Vec<ObjectIdentifier>,
    /// Where its last cross-reference section starts, as it says.
    pub(super) section: Option<usize>,
    /// Whether hayro finds all it looks for from that section: it repairs the file otherwise.
    pub(super) is_sound: bool,
    pub(super) encryptions: Vec<Encryption>,
    /// For an encrypted document, where its objects are, those of its object streams, and what says
    /// how long these are.
    pub(super) objects: Objects,
    pub(super) containers: Vec<(u32, Vec<usize>)>,
    pub(super) lengths: Vec<ObjectIdentifier>,
}

pub(super) struct Structure<'d> {
    pub(super) data: &'d [u8],
    pub(super) limits: &'d Limits,
    pub(super) work: Work<'d>,
    /// What the streams checked decode to together.
    total: u64,
    /// The objects the object streams hold: hayro keeps where each is.
    members: u64,
    /// Where the objects read as object streams start.
    read: HashSet<usize>,
    /// What the object streams checked decode to, by where their dictionary starts.
    pub(super) sizes: HashMap<usize, u64>,
}

impl<'d> Structure<'d> {
    fn new(data: &'d [u8], limits: &'d Limits) -> Self {
        Self {
            data,
            limits,
            work: Work::new(data.len(), limits),
            total: 0,
            members: 0,
            read: HashSet::new(),
            sizes: HashMap::new(),
        }
    }

    /// Check the object streams `entries` name, and whether hayro finds all it looks for where they
    /// say.
    fn is_sound(&mut self, entries: &Entries<'d>) -> Result<bool> {
        if !self.sound_objects(entries)? {
            return Ok(false);
        }
        let sections = self.total;
        let places = entries.objects();
        self.containers(&places, &entries.containers())?;
        if self.sound_members(entries, &places)? {
            return Ok(true);
        }
        // They are to check again with what hayro would find.
        self.total = sections;
        self.members = 0;
        self.read.clear();
        self.sizes.clear();
        Ok(false)
    }

    /// Check what hayro decodes once it has read the whole file to repair it.
    fn repaired(&mut self, entries: &Entries<'d>) -> Result<Found> {
        let (mut objects, mut containers) = (entries.objects(), entries.containers());
        let found = repair::scan(self.data, &mut self.work)?;
        let starts = found.objects.iter();
        let starts = starts.filter(|(id, _)| id.gen_number == 0);
        objects.add(starts.map(|(id, place)| (id.obj_number, place.start)));
        for (start, number) in &found.typed {
            self.object_stream(*start, &objects)?;
            if let Some(number) = number {
                containers.entry(*number).or_default();
            }
        }
        self.containers(&objects, &containers)?;
        self.trailers(&found)?;
        Ok(found)
    }

    /// What `entries`, and `found` in a file to repair, tell.
    fn facts(&mut self, entries: &Entries<'d>, found: Option<Found>) -> Result<Facts> {
        let mut facts = Facts {
            catalogs: Vec::new(),
            section: last_section(self.data),
            is_sound: found.is_none(),
            encryptions: Vec::new(),
            objects: Objects::default(),
            containers: Vec::new(),
            lengths: Vec::new(),
        };
        if let Some(trailer) = &entries.trailer {
            facts.catalogs.extend(reference(trailer, b"Root"));
            facts.encryptions.extend(Encryption::of(trailer));
        }
        let found = found.unwrap_or_default();
        facts.catalogs.extend(found.catalogs.keys());
        let last = found.last_catalog.map(|it| ObjectIdentifier::new(it, 0));
        facts.catalogs.extend(last);
        for encryption in found.encryptions {
            if !facts.encryptions.contains(&encryption) {
                facts.encryptions.push(encryption);
            }
        }
        if facts.encryptions.is_empty() {
            return Ok(facts);
        }
        let objects = found.objects.iter();
        let objects = objects.map(|(id, place)| (id.obj_number, place.start));
        facts.objects = entries.objects();
        facts.objects.add(objects);
        let mut wrong = HashSet::new();
        for (number, start) in facts.objects.all() {
            if !self.is_object(*number, *start)? {
                wrong.insert((*number, *start));
            }
        }
        facts.objects.remove(&wrong);
        let mut numbers: Vec<u32> = entries.containers().into_keys().collect();
        numbers.extend(found.typed.iter().filter_map(|(_, number)| *number));
        numbers.sort_unstable();
        numbers.dedup();
        for number in numbers {
            let starts = facts.objects.starts_of(number).iter();
            let starts: Vec<usize> = starts.map(|(_, at)| *at).collect();
            for start in &starts {
                let dict = dictionary_of(self.data, *start);
                let stream = dict.map(|dict| self.stream_at(dict)).transpose()?.flatten();
                let length = stream.and_then(|stream| reference(stream.dict(), b"Length"));
                facts.lengths.extend(length);
            }
            facts.containers.push((number, starts));
        }
        Ok(facts)
    }

    /// Whether object `number` is written at `start`, and can be read: hayro repairs the file
    /// otherwise.
    fn is_object(&mut self, number: u32, start: usize) -> Result<bool> {
        let mut reader = Reader::new(self.data);
        reader.jump(start);
        let is_there = reader.clone().skip::<ObjectIdentifier>(false).is_some();
        let id = reader.read_without_context::<ObjectIdentifier>();
        reader.skip_white_spaces_and_comments();
        let is_right = is_there && id.is_some_and(|id| id.obj_number == number);
        let is_read = is_right && reader.skip::<Object<'_>>(false).is_some();
        self.work.read(reader.offset().saturating_sub(start))?;
        Ok(is_read)
    }

    /// Check the streams of the cross-reference `startxref` leads to, and read it.
    fn cross_reference(&mut self) -> Result<Entries<'d>> {
        let mut entries = Entries::new(self.data);
        let mut visited = HashSet::new();
        while let Some(at) = entries.next_section() {
            if !visited.insert(at) {
                entries.is_whole = false;
                continue;
            }
            if visited.len() > MAX_SECTIONS {
                entries.is_whole = false;
                break;
            }
            self.limits.check_time()?;
            let mut reader = Reader::new(self.data);
            reader.jump(at);
            reader.skip_white_spaces_and_comments();
            let mut object = reader.clone();
            if object.read_without_context::<ObjectIdentifier>().is_none() {
                entries.table(&mut reader)?;
            } else if let Some(section) = self.next_stream(&mut object)? {
                self.section(&section, &mut entries)?;
            } else {
                entries.is_whole = false;
            }
        }
        Ok(entries)
    }

    /// Check and read cross-reference stream `section`.
    fn section(&mut self, section: &Stream<'d>, entries: &mut Entries<'d>) -> Result<()> {
        let dict = section.dict();
        entries.follow(dict, b"Prev");
        entries.trailer.get_or_insert_with(|| dict.clone());
        // Without these, hayro does not decode it.
        let (Some(size), Some(widths)) = (dict.get::<u32>(b"Size"), dict.get::<[u8; 3]>(b"W"))
        else {
            entries.is_whole = false;
            return Ok(());
        };
        self.count(section, &Objects::default())?;
        entries.rows(section, size, widths)
    }

    /// Check those of `objects` that are in `containers`, object streams if they are streams.
    fn containers(&mut self, objects: &Objects, containers: &Containers) -> Result<()> {
        for (number, uses) in containers {
            for (_, start) in objects.starts_of(*number) {
                self.work.read(0)?;
                // Many entries may lead to one object.
                if !self.read.insert(*start) {
                    continue;
                }
                if let Some(dict) = dictionary_of(self.data, *start) {
                    self.work.read(dict.saturating_sub(*start))?;
                    let size = self.object_stream(dict, objects)?;
                    self.check_uses(dict, size, *uses)?;
                }
            }
        }
        Ok(())
    }

    /// Check that the object stream whose dictionary starts at `start` can be read, when it decodes
    /// to much and holds `uses` objects: hayro keeps it then, and otherwise decodes it again for
    /// each object looked for there.
    fn check_uses(&mut self, start: usize, size: u64, uses: u64) -> Result<()> {
        if size.saturating_mul(uses.max(FEWEST_USES)) <= MAX_AGAIN {
            return Ok(());
        }
        self.limits.check_time()?;
        match self.stream_at(start)? {
            Some(stream)
                if has_reference(stream.dict(), &PARAMETERS) || stream.decoded_data().is_err() =>
            {
                Err(exceeded("object streams that cannot be read"))
            }
            _ => Ok(()),
        }
    }

    /// Check the object stream whose dictionary starts at `start`. Returns what it decodes to.
    fn object_stream(&mut self, start: usize, objects: &Objects) -> Result<u64> {
        if let Some(size) = self.sizes.get(&start) {
            return Ok(*size);
        }
        let Some(stream) = self.stream_at(start)? else {
            self.sizes.insert(start, 0);
            return Ok(0);
        };
        let counted = self.count(&stream, objects)?;
        self.sizes.insert(start, counted);
        // Two numbers and what separates them, for each object, before the first one.
        let number = |key: &[u8]| stream.dict().get::<usize>(key).map_or(u64::MAX, as_u64);
        let most = number(b"First").min(counted) / 4;
        self.members = self.members.saturating_add(number(b"N").min(most));
        if self.members > MAX_ENTRIES {
            return Err(exceeded("objects in object streams"));
        }
        Ok(counted)
    }

    /// The stream whose dictionary starts at `start`, or after blanks.
    pub(super) fn stream_at(&mut self, start: usize) -> Result<Option<Stream<'d>>> {
        let mut reader = Reader::new(self.data);
        reader.jump(start);
        self.next_stream(&mut reader)
    }

    /// The stream whose dictionary comes next.
    fn next_stream(&mut self, reader: &mut Reader<'d>) -> Result<Option<Stream<'d>>> {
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
        // What another object says cannot be read yet. The parameters of `FlateDecode` add nothing
        // to what it decodes to.
        let only_flate = matches!(stream.filters()[..], [Filter::FlateDecode]);
        if has_reference(stream.dict(), &[b"F", b"Filter"])
            || !only_flate && has_reference(stream.dict(), &PARAMETERS)
        {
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
        Ok(counted)
    }

    /// The most `stream`, read as `raw` up to the first `endstream`, may hold when another object
    /// gives its length: all the rest of the file if that one cannot be read yet.
    pub(super) fn longest<'b>(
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

/// Where the parameters of the filters of a stream are.
pub(super) const PARAMETERS: [&[u8]; 2] = [b"DP", b"DecodeParms"];

/// Where what comes after the number of the object at `start` starts.
pub(super) fn dictionary_of(data: &[u8], start: usize) -> Option<usize> {
    let mut reader = Reader::new(data);
    reader.jump(start);
    reader.read_without_context::<ObjectIdentifier>()?;
    reader.skip_white_spaces_and_comments();
    Some(reader.offset())
}

/// Whether one of the entries `keys` of `dict` is, or holds, a reference to another object.
pub(super) fn has_reference(dict: &Dict<'_>, keys: &[&[u8]]) -> bool {
    let values = keys
        .iter()
        .filter_map(|key| dict.get_raw::<Object<'_>>(key));
    let mut pending: Vec<_> = values.collect();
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
