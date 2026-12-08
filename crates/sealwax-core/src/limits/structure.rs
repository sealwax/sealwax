//! The streams hayro decodes as soon as it opens a document, bounded before it does.

use super::{Limits, exceeded};
use crate::decode::{Step, decoded_size};
use crate::error::Result;

/// Check, in the bytes of a file, the object streams and cross-reference streams hayro decodes
/// whole as soon as it opens the document, before anything else can look at them. Each is decoded
/// as a stream, without keeping its bytes, from its `stream` keyword: its filters end by
/// themselves (deflate's last block, the end markers), whatever its `/Length` says or the bytes
/// after it. Together they may decode to [`Limits::max_stream_bytes`], at every stage.
///
/// Streams with an indirect `/Filter` or with filters not decoded here, and encrypted ones
/// (object streams of an encrypted document), are not checked here.
pub(crate) fn check_structure_streams(data: &[u8], limits: &Limits) -> Result<()> {
    let mut total: u64 = 0;
    for kind in [&b"/ObjStm"[..], b"/XRef"] {
        for found in memchr::memmem::find_iter(data, kind) {
            let from = found + kind.len();
            // `/XRefStm` and other longer names are not this one.
            if data.get(from).is_some_and(|b| b.is_ascii_alphanumeric()) {
                continue;
            }
            let Some(dict) = enclosing_dictionary(data, found) else {
                continue;
            };
            let Some(steps) = filter_steps(dict.text) else {
                continue;
            };
            let Some(start) = data.get(dict.stream_data..) else {
                continue;
            };
            limits.check_time()?;
            let left = limits.max_stream_bytes.saturating_sub(total);
            let Some(counted) = decoded_size(start, &steps, left) else {
                return Err(exceeded("max_stream_bytes"));
            };
            total = total.saturating_add(counted);
        }
    }
    Ok(())
}

/// The dictionary text of the stream object around `at` (from its `obj` keyword to its `stream`
/// keyword), and where its data starts.
struct StreamDictionary<'d> {
    text: &'d [u8],
    stream_data: usize,
}

/// How far around a name its stream dictionary is looked for.
const DICTIONARY_REACH: usize = 4096;

fn enclosing_dictionary(data: &[u8], at: usize) -> Option<StreamDictionary<'_>> {
    let back = at.saturating_sub(DICTIONARY_REACH);
    let header = rfind(data.get(back..at)?, b"obj").map(|i| back + i + 3)?;
    let ahead = data.get(at..(at + DICTIONARY_REACH).min(data.len()))?;
    let keyword = at + find(ahead, b"stream", 0)?;
    let text = data.get(header..keyword)?;
    if find(text, b"endobj", 0).is_some() {
        return None;
    }
    // The data starts after the end of line that follows the keyword, blanks before it skipped.
    let mut start = keyword + b"stream".len();
    while matches!(data.get(start), Some(b' ' | b'\t')) {
        start += 1;
    }
    if data.get(start) == Some(&b'\r') {
        start += 1;
    }
    if data.get(start) == Some(&b'\n') {
        start += 1;
    }
    Some(StreamDictionary {
        text,
        stream_data: start,
    })
}

/// The filters `/Filter` names in `dictionary`, directly, when they are all ones
/// [`decoded_size`] decodes (by their full or abbreviated names).
fn filter_steps(dictionary: &[u8]) -> Option<Vec<Step>> {
    let at = find(dictionary, b"/Filter", 0)? + b"/Filter".len();
    let rest = dictionary.get(at..)?;
    let rest = rest.get(rest.iter().position(|b| !b.is_ascii_whitespace())?..)?;
    let names: &[u8] = if rest.first() == Some(&b'[') {
        rest.get(1..rest.iter().position(|b| *b == b']')?)?
    } else {
        let end = rest
            .iter()
            .skip(1)
            .position(|b| b.is_ascii_whitespace() || b"/<>[]()".contains(b))
            .map_or(rest.len(), |p| p + 1);
        rest.get(..end)?
    };
    let mut steps = Vec::new();
    for name in names.split(|b| b.is_ascii_whitespace() || *b == b'/') {
        steps.push(match name {
            b"" => continue,
            b"FlateDecode" | b"Fl" => Step::Flate,
            b"LZWDecode" | b"LZW" => Step::Lzw { early_change: true },
            b"RunLengthDecode" | b"RL" => Step::RunLength,
            b"ASCII85Decode" | b"A85" => Step::Ascii85,
            b"ASCIIHexDecode" | b"AHx" => Step::AsciiHex,
            _ => return None,
        });
    }
    (!steps.is_empty()).then_some(steps)
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    let first = *needle.first()?;
    let mut at = from;
    while at + needle.len() <= haystack.len() {
        let next = haystack.get(at..)?.iter().position(|b| *b == first)?;
        at += next;
        if haystack.get(at..at + needle.len())? == needle {
            return Some(at);
        }
        at += 1;
    }
    None
}

fn rfind(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .rposition(|window| window == needle)
}
