//! The end of a saved file: objects packed into object streams, the cross-reference section (a
//! table or a stream), the trailer and the file identifier.

use std::io::Write as _;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use sha2::{Digest, Sha256};

use crate::encrypt::Security;
use crate::error::Result;
use crate::limits::Limits;
use crate::object::{Dict, Name, ObjId, Object, Stream};
use crate::serialize;
use crate::serialize::{Refs, SameRefs};
use crate::trailer::XrefKind;

/// Objects packed in each object stream (qpdf uses the same).
const OBJECTS_PER_STREAM: usize = 100;

/// Where an object of the output is.
#[derive(Debug, Clone, Copy)]
pub(super) enum Entry {
    /// The head of the free list (object 0).
    Free,
    /// At this offset, with this generation.
    InFile(usize, u16),
    /// Inside an object stream, at this index.
    InStream { stream: u32, index: u32 },
}

/// Packs objects into object streams of [`OBJECTS_PER_STREAM`], numbered after the objects.
pub(super) struct Packer {
    pub(super) next_number: u32,
    pending: Vec<(u32, Vec<u8>)>,
}

impl Packer {
    pub(super) fn new(next_number: u32) -> Self {
        Self {
            next_number,
            pending: Vec::new(),
        }
    }

    pub(super) fn push(
        &mut self,
        number: u32,
        object: &Object,
        refs: &impl Refs,
        out: &mut Vec<u8>,
        entries: &mut Vec<(u32, Entry)>,
        security: Option<&mut Security>,
    ) {
        let mut body = Vec::new();
        serialize::direct(&mut body, object, refs);
        self.pending.push((number, body));
        if self.pending.len() == OBJECTS_PER_STREAM {
            self.flush(out, entries, security);
        }
    }

    /// Writes the pending objects as one object stream (ISO 32000-1, 7.5.7), encrypted with
    /// `security` if given.
    pub(super) fn flush(
        &mut self,
        out: &mut Vec<u8>,
        entries: &mut Vec<(u32, Entry)>,
        security: Option<&mut Security>,
    ) {
        if self.pending.is_empty() {
            return;
        }
        let stream_number = self.next_number;
        self.next_number += 1;
        let mut header = Vec::new();
        let mut body = Vec::new();
        for ((number, bytes), index) in self.pending.iter().zip(0..) {
            serialize::push_display(&mut header, format_args!("{number} {} ", body.len()));
            body.extend_from_slice(bytes);
            body.push(b'\n');
            entries.push((
                *number,
                Entry::InStream {
                    stream: stream_number,
                    index,
                },
            ));
        }
        let first = header.len();
        let count = self.pending.len();
        header.extend_from_slice(&body);
        let mut dict = Dict::new();
        dict.insert("Type", Name::from("ObjStm"));
        dict.insert("N", i64::try_from(count).unwrap_or(i64::MAX));
        dict.insert("First", i64::try_from(first).unwrap_or(i64::MAX));
        dict.insert("Filter", Name::from("FlateDecode"));
        let mut data = deflate(&header);
        if let Some(security) = security {
            data = security.stream_data(stream_number, &data);
        }
        let stream = Stream { dict, data };
        entries.push((stream_number, Entry::InFile(out.len(), 0)));
        serialize::indirect(
            out,
            ObjId::new(stream_number),
            &Object::Stream(stream),
            &SameRefs,
        );
        self.pending.clear();
    }
}

/// Writes the cross-reference section for `entries`, the trailer, `startxref` and `%%EOF`.
/// For a stream, `xref_number` is the number of the cross-reference stream itself.
pub(super) fn finish(
    out: &mut Vec<u8>,
    kind: XrefKind,
    mut entries: Vec<(u32, Entry)>,
    mut trailer: Dict,
    xref_number: Option<u32>,
) {
    let xref_offset = out.len();
    match (kind, xref_number) {
        (XrefKind::Stream, Some(number)) => {
            entries.push((number, Entry::InFile(xref_offset, 0)));
            entries.sort_by_key(|(number, _)| *number);
            let widest = entries
                .iter()
                .map(|(_, entry)| match entry {
                    Entry::Free => 0,
                    Entry::InFile(offset, _) => *offset,
                    Entry::InStream { stream, .. } => *stream as usize,
                })
                .max()
                .unwrap_or(0);
            let width = bytes_needed(widest);
            let mut data = Vec::with_capacity(entries.len() * (width + 3));
            for (_, entry) in &entries {
                let (kind, field2, field3) = match *entry {
                    Entry::Free => (0, 0, 0xffff),
                    Entry::InFile(offset, generation) => (1, offset, usize::from(generation)),
                    Entry::InStream { stream, index } => (2, stream as usize, index as usize),
                };
                data.push(kind);
                data.extend_from_slice(&field2.to_be_bytes()[size_of::<usize>() - width..]);
                data.extend_from_slice(&field3.to_be_bytes()[size_of::<usize>() - 2..]);
            }
            trailer.insert("Type", Name::from("XRef"));
            trailer.insert(
                "W",
                vec![
                    Object::Integer(1),
                    Object::Integer(i64::try_from(width).unwrap_or(8)),
                    Object::Integer(2),
                ],
            );
            trailer.insert(
                "Index",
                runs(&entries)
                    .into_iter()
                    .flat_map(|(start, count)| [Object::from(start), Object::from(count)])
                    .collect::<Vec<_>>(),
            );
            trailer.insert("Filter", Name::from("FlateDecode"));
            let stream = Stream {
                dict: trailer,
                data: deflate(&data),
            };
            serialize::indirect(out, ObjId::new(number), &Object::Stream(stream), &SameRefs);
        }
        _ => {
            entries.sort_by_key(|(number, _)| *number);
            out.extend_from_slice(b"xref\n");
            let mut at = 0;
            for (start, count) in runs(&entries) {
                serialize::push_display(out, format_args!("{start} {count}\n"));
                for (_, entry) in &entries[at..at + count as usize] {
                    match entry {
                        Entry::InFile(offset, generation) => serialize::push_display(
                            out,
                            format_args!("{offset:010} {generation:05} n\r\n"),
                        ),
                        // Object streams are only written with a cross-reference stream.
                        Entry::Free | Entry::InStream { .. } => {
                            out.extend_from_slice(b"0000000000 65535 f\r\n");
                        }
                    }
                }
                at += count as usize;
            }
            out.extend_from_slice(b"trailer\n");
            serialize::dict(out, &trailer, &SameRefs);
            out.push(b'\n');
        }
    }
    serialize::push_display(out, format_args!("startxref\n{xref_offset}\n%%EOF\n"));
}

/// Consecutive numbers of `entries` (sorted) as `(first, count)`.
fn runs(entries: &[(u32, Entry)]) -> Vec<(u32, u32)> {
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for (number, _) in entries {
        match runs.last_mut() {
            Some((start, count)) if *start + *count == *number => *count += 1,
            _ => runs.push((*number, 1)),
        }
    }
    runs
}

fn bytes_needed(value: usize) -> usize {
    let bits = usize::BITS - value.leading_zeros();
    (bits as usize).div_ceil(8).max(1)
}

fn deflate(data: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::with_capacity(data.len() / 4), Compression::default());
    // Writing into a Vec cannot fail.
    let _ = encoder.write_all(data);
    encoder.finish().unwrap_or_default()
}

/// 16 bytes identifying this version of the file: the start of its SHA-256.
pub(super) fn digest(data: &[u8], limits: &Limits) -> Result<Vec<u8>> {
    let mut hash = Sha256::new();
    for chunk in data.chunks(256 * 1024) {
        limits.check_time()?;
        hash.update(chunk);
    }
    limits.check_time()?;
    Ok(hash.finalize()[..16].to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_group_consecutive_numbers() {
        let entries: Vec<(u32, Entry)> = [0, 1, 2, 5, 6, 9]
            .into_iter()
            .map(|n| (n, Entry::Free))
            .collect();
        assert_eq!(runs(&entries), vec![(0, 3), (5, 2), (9, 1)]);
    }

    #[test]
    fn field_width_fits_the_largest_value() {
        assert_eq!(bytes_needed(0), 1);
        assert_eq!(bytes_needed(255), 1);
        assert_eq!(bytes_needed(256), 2);
        assert_eq!(bytes_needed(16_777_216), 4);
    }
}
