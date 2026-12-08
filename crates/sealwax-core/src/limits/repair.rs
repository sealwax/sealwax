//! What hayro finds when it reads a file from start to end, its cross-reference being wrong.

use std::collections::{HashMap, HashSet};

use hayro_syntax::object::{Dict, MaybeRef, Name, Object, ObjectIdentifier};
use hayro_syntax::reader::{Reader, ReaderContext, ReaderExt as _};

use super::work::{Work, as_u64, read_in_vain};
use crate::error::Result;

/// What reading the whole file finds.
pub(super) struct Found {
    /// Where the objects start, by number.
    pub(super) objects: HashMap<u32, usize>,
    /// Where the dictionaries that say they are those of an object stream start.
    pub(super) typed: Vec<usize>,
    /// The numbers of the objects hayro then takes for object streams: for each of `typed`, the
    /// last object read, which may be another one.
    pub(super) containers: HashSet<u32>,
    /// The trailers whose catalog is in an object stream: hayro decodes it for each.
    pub(super) trailers: u64,
}

struct Scan<'d, 'w> {
    reader: Reader<'d>,
    work: &'w mut Work<'d>,
    /// Those of generation 0, as object streams are, each where it is last.
    objects: HashMap<u32, usize>,
    last: Option<u32>,
    typed: Vec<usize>,
    containers: HashSet<u32>,
    catalogs: Vec<u32>,
}

/// Read `data` from start to end.
pub(super) fn scan<'d>(data: &'d [u8], work: &mut Work<'d>) -> Result<Found> {
    let mut scan = Scan {
        reader: Reader::new(data),
        work,
        objects: HashMap::new(),
        last: None,
        typed: Vec::new(),
        containers: HashSet::new(),
        catalogs: Vec::new(),
    };
    while let Some(byte) = scan.reader.peek_byte() {
        let known = if byte.is_ascii_digit() {
            scan.object()?
        } else {
            scan.dictionary()?
        };
        if !known {
            scan.skip_word()?;
        }
    }
    let in_streams = |catalog: &&u32| !scan.objects.contains_key(catalog);
    let trailers = scan.catalogs.iter().filter(in_streams).count();
    Ok(Found {
        trailers: as_u64(trailers),
        objects: scan.objects,
        typed: scan.typed,
        containers: scan.containers,
    })
}

impl Scan<'_, '_> {
    /// Read the number of an object, and keep where it starts if an object follows.
    fn object(&mut self) -> Result<bool> {
        let start = self.reader.offset();
        let identifier = identifier(&mut self.reader);
        self.work.read(self.reader.offset() - start)?;
        let Some(id) = identifier else {
            self.reader.jump(start);
            return Ok(false);
        };
        let mut object = self.reader.clone();
        object.skip_white_spaces_and_comments();
        let read = object.skip::<Object<'_>>(false).is_some();
        self.work.read(object.offset() - self.reader.offset())?;
        if read {
            if id.gen_number == 0 {
                self.objects.insert(id.obj_number, start);
            }
            self.last = Some(id.obj_number);
        } else {
            self.work.read(read_in_vain(&object))?;
        }
        Ok(true)
    }

    fn dictionary(&mut self) -> Result<bool> {
        let start = self.reader.offset();
        if self.reader.peek_tag(b"<<").is_none() {
            return Ok(false);
        }
        let ctx = ReaderContext::dummy();
        let Some(dict) = self.reader.read_with_context::<Dict<'_>>(&ctx) else {
            self.work.read(read_in_vain(&self.reader))?;
            return Ok(false);
        };
        self.work.read(self.reader.offset() - start)?;
        if let Some(MaybeRef::Ref(catalog)) = dict.get_raw::<Object<'_>>(b"Root") {
            self.catalogs.push(catalog.obj_number);
        }
        if dict.get::<Name<'_>>(b"Type").as_deref() == Some(b"ObjStm") {
            let mut after = self.reader.clone();
            after.skip_white_spaces_and_comments();
            if after.forward_tag(b"stream").is_some() {
                self.typed.push(start);
                self.containers.extend(self.last);
            }
        }
        Ok(true)
    }

    fn skip_word(&mut self) -> Result<()> {
        let start = self.reader.offset();
        self.reader.forward_while(|byte| !is_white_space(byte));
        if self.reader.offset() == start {
            self.reader.forward();
        }
        self.work.read(self.reader.offset() - start)
    }
}

/// The number of an object, up to its `obj`. `reader` stays where reading it failed.
fn identifier(reader: &mut Reader<'_>) -> Option<ObjectIdentifier> {
    let obj_number = reader.read_without_context::<u32>()?;
    reader.skip_white_spaces_and_comments();
    let gen_number = reader.read_without_context::<i32>()?;
    reader.skip_white_spaces_and_comments();
    reader.forward_tag(b"obj")?;
    Some(ObjectIdentifier::new(obj_number, gen_number))
}

fn is_white_space(byte: u8) -> bool {
    matches!(byte, b'\0' | b'\t' | b'\n' | b'\x0c' | b'\r' | b' ')
}
