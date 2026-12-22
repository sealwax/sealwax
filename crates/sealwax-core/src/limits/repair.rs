//! What hayro finds when it reads a file from start to end, its cross-reference being wrong.

use std::collections::HashMap;
use std::ops::Range;

use hayro_syntax::object::{Dict, MaybeRef, Name, Object, ObjectIdentifier};
use hayro_syntax::reader::{Reader, ReaderContext, ReaderExt as _};

use super::opening::Encryption;
use super::work::{Work, read_in_vain};
use super::{Limits, exceeded};
use crate::error::Result;

/// How many ways a document may be said to be encrypted: its revisions keep one.
const MAX_ENCRYPTIONS: usize = 16;

/// How many bytes of a comment are passed in the time one of an object is read. Looking for the
/// number of an object reads little else more than once: a comment ends with its line, and each
/// percentage of a long one starts another.
const COMMENTS: usize = 8;

/// What reading the whole file finds.
#[derive(Default)]
pub(super) struct Found {
    /// Where the objects are, each where it is last.
    pub(super) objects: HashMap<ObjectIdentifier, Range<usize>>,
    /// Where the dictionaries that say they are those of an object stream start, with the number of
    /// the object hayro then takes for it: the last one read, which may be another.
    pub(super) typed: Vec<(usize, Option<u32>)>,
    /// The catalogs, with how many trailers name each.
    pub(super) catalogs: HashMap<ObjectIdentifier, u64>,
    /// Where the last trailer that names each catalog starts.
    trailers: HashMap<ObjectIdentifier, usize>,
    /// The last dictionary that says it is a catalog, when no trailer leads to one.
    pub(super) last_catalog: Option<u32>,
    /// How the trailers say the document is encrypted.
    pub(super) encryptions: Vec<Encryption>,
}

/// Where the trailer of a file to repair starts in `data`: hayro takes the last dictionary that
/// names a catalog it can use, `catalog`, be it that of a table or of a cross-reference stream.
///
/// # Errors
/// [`crate::Error::LimitExceeded`] when that takes reading the file too many times over, and
/// [`crate::Error::Timeout`].
pub(crate) fn last_trailer(
    data: &[u8],
    catalog: ObjectIdentifier,
    limits: &Limits,
) -> Result<Option<usize>> {
    let found = scan(data, &mut Work::new(data.len(), limits))?;
    Ok(found.trailers.get(&catalog).copied())
}

struct Scan<'d, 'w> {
    reader: Reader<'d>,
    work: &'w mut Work<'d>,
    last: Option<u32>,
    found: Found,
}

/// Read `data` from start to end.
pub(super) fn scan<'d>(data: &'d [u8], work: &mut Work<'d>) -> Result<Found> {
    let mut scan = Scan {
        reader: Reader::new(data),
        work,
        last: None,
        found: Found::default(),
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
    Ok(scan.found)
}

impl Scan<'_, '_> {
    /// Read the number of an object, and keep where it starts if an object follows.
    fn object(&mut self) -> Result<bool> {
        let start = self.reader.offset();
        let identifier = identifier(&mut self.reader);
        self.work.read((self.reader.offset() - start) / COMMENTS)?;
        let Some(id) = identifier else {
            self.reader.jump(start);
            return Ok(false);
        };
        let mut object = self.reader.clone();
        object.skip_white_spaces_and_comments();
        let read = object.skip::<Object<'_>>(false).is_some();
        self.work.read(object.offset() - self.reader.offset())?;
        if read {
            self.found.objects.insert(id, start..object.offset());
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
            *self.found.catalogs.entry(catalog.into()).or_default() += 1;
            self.found.trailers.insert(catalog.into(), start);
            self.encryption(&dict)?;
        }
        if dict.get::<Name<'_>>(b"Type").as_deref() == Some(b"Catalog") {
            self.found.last_catalog = self.last;
        }
        if dict.get::<Name<'_>>(b"Type").as_deref() == Some(b"ObjStm") {
            let mut after = self.reader.clone();
            after.skip_white_spaces_and_comments();
            if after.forward_tag(b"stream").is_some() {
                self.found.typed.push((start, self.last));
            }
        }
        Ok(true)
    }

    fn encryption(&mut self, trailer: &Dict<'_>) -> Result<()> {
        if let Some(encryption) = Encryption::of(trailer)
            && !self.found.encryptions.contains(&encryption)
        {
            self.found.encryptions.push(encryption);
            if self.found.encryptions.len() > MAX_ENCRYPTIONS && self.work.is_bounded() {
                return Err(exceeded("trailers"));
            }
        }
        Ok(())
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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use crate::limits::Limits;

    /// Each percentage of a line starts a comment, read to the end of the line: a text attached to a
    /// damaged document would have it refused.
    #[test]
    fn the_comments_of_a_long_line_count_for_less_than_objects() {
        let line = "12.50%; ".repeat(2_000);
        let limits = Limits::default();
        let mut work = Work::new(line.len(), &limits);
        scan(line.as_bytes(), &mut work).unwrap();
        // Half of the line for each percentage.
        let passed = 2_000 * 8_000;
        assert!(
            (passed / 8..passed / 7).contains(&work.read),
            "{}",
            work.read
        );
    }
}
