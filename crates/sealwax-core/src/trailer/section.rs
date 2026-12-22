//! Where the last cross-reference section of a file is, and its trailer, read from its bytes.

use hayro_syntax::object::Dict as HayroDict;
use hayro_syntax::reader::{Reader, ReaderContext, ReaderExt};

use super::XrefKind;
use crate::object::{Converter, Dict, Object, StreamData};

/// How many bytes from the end `startxref` is looked for in.
const STARTXREF_WINDOW: usize = 4096;

/// The offset `startxref` gives, if it is inside the file.
pub(super) fn startxref(data: &[u8]) -> Option<usize> {
    let at = rfind(data, b"startxref", STARTXREF_WINDOW)?;
    let mut reader = Reader::new(data.get(at + b"startxref".len()..)?);
    reader.skip_white_spaces_and_comments();
    let offset = usize::try_from(reader.read_without_context::<i64>()?).ok()?;
    (offset < data.len()).then_some(offset)
}

/// The cross-reference section at `offset`: a table and its trailer, or a stream's dictionary.
pub(super) fn section_at(data: &[u8], offset: usize) -> Option<(XrefKind, Dict)> {
    let mut reader = Reader::new(data.get(offset..)?);
    reader.skip_white_spaces_and_comments();
    let start = offset + reader.offset();
    if data.get(start..)?.starts_with(b"xref") {
        let trailer = find(data, b"trailer", start)?;
        return Some((XrefKind::Table, dict_at(data, trailer + b"trailer".len())?));
    }
    // `N G obj << /Type /XRef ... >> stream`
    let header = data.get(..data.len().min(start + 64))?;
    let obj = find(header, b"obj", start)?;
    let dict = dict_at(data, obj + b"obj".len())?;
    (dict.get(b"Type").and_then(Object::as_name) == Some(b"XRef"))
        .then_some((XrefKind::Stream, dict))
}

/// The dictionary that starts at `offset`, after white space. References are kept as such.
pub(super) fn dict_at(data: &[u8], offset: usize) -> Option<Dict> {
    let mut reader = Reader::new(data.get(offset..)?);
    reader.skip_white_spaces_and_comments();
    let dict = reader.read_with_context::<HayroDict<'_>>(&ReaderContext::dummy())?;
    let converter = Converter {
        decrypted: false,
        stream_data: StreamData::Skip,
    };
    converter.dict_of(&dict).ok()
}

/// Last occurrence of `needle` within the `window` last bytes.
pub(super) fn rfind(data: &[u8], needle: &[u8], window: usize) -> Option<usize> {
    let start = data.len().saturating_sub(window);
    data.get(start..)?
        .windows(needle.len())
        .rposition(|w| w == needle)
        .map(|at| start + at)
}

/// First occurrence of `needle` at or after `from`.
fn find(data: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    data.get(from..)?
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|at| from + at)
}
