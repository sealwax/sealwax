//! Where the last cross-reference section of a file is, and its trailer, read from its bytes.

use hayro_syntax::object::{
    Dict as HayroDict, Name as HayroName, ObjectIdentifier, String as HayroString,
};
use hayro_syntax::reader::{Reader, ReaderContext, ReaderExt};

use super::XrefKind;
use crate::object::{Converter, Dict, StreamData};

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

/// Whether `dict`, a trailer, names the catalog `root`.
pub(super) fn names(dict: &HayroDict<'_>, root: ObjectIdentifier) -> bool {
    dict.get_ref(b"Root").map(ObjectIdentifier::from) == Some(root)
}

/// The trailer after the last keyword of `data`, if it names the catalog `root`: hayro does not see
/// one that follows its keyword without white space.
pub(super) fn after_last_keyword(data: &[u8], root: ObjectIdentifier) -> Option<HayroDict<'_>> {
    let keyword = b"trailer";
    let at = rfind(data, keyword, data.len())?;
    read_dict(data, at + keyword.len()).filter(|dict| names(dict, root))
}

/// The cross-reference section at `offset`: a table and its trailer, or a stream's dictionary.
pub(super) fn section_at(data: &[u8], offset: usize) -> Option<(XrefKind, Dict)> {
    let (kind, dict) = read_section(data, offset)?;
    let is_said = dict.get::<HayroName<'_>>(b"Type").as_deref() == Some(b"XRef");
    if kind == XrefKind::Stream && !is_said {
        return None;
    }
    Some((kind, converted(&dict).ok()?))
}

/// As [`section_at`], as hayro reads it: a stream need not say what it is.
pub(super) fn read_section(data: &[u8], offset: usize) -> Option<(XrefKind, HayroDict<'_>)> {
    let mut reader = Reader::new(data.get(offset..)?);
    reader.skip_white_spaces_and_comments();
    let start = offset + reader.offset();
    if data.get(start..)?.starts_with(b"xref") {
        let trailer = find(data, b"trailer", start)?;
        return Some((
            XrefKind::Table,
            read_dict(data, trailer + b"trailer".len())?,
        ));
    }
    // `N G obj << /Type /XRef ... >> stream`
    reader.read_without_context::<ObjectIdentifier>()?;
    let dict = read_dict(data, offset + reader.offset())?;
    Some((XrefKind::Stream, dict))
}

/// The dictionary that starts at `offset`, after white space.
pub(super) fn read_dict(data: &[u8], offset: usize) -> Option<HayroDict<'_>> {
    let mut reader = Reader::new(data.get(offset..)?);
    reader.skip_white_spaces_and_comments();
    reader.read_with_context::<HayroDict<'_>>(&ReaderContext::dummy())
}

/// The string `data` starts with, as it is written.
pub(super) fn string_at_start(data: &[u8]) -> Option<Vec<u8>> {
    let mut reader = Reader::new(data);
    reader.skip_white_spaces_and_comments();
    let string = reader.read_with_context::<HayroString<'_>>(&ReaderContext::dummy())?;
    Some(string.as_bytes().to_vec())
}

/// `dict`, its references kept as such.
pub(super) fn converted(dict: &HayroDict<'_>) -> crate::Result<Dict> {
    let converter = Converter {
        decrypted: false,
        stream_data: StreamData::Skip,
    };
    converter.dict_of(dict)
}

/// Last occurrence of `needle` within the `window` last bytes.
fn rfind(data: &[u8], needle: &[u8], window: usize) -> Option<usize> {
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
