//! The objects an object stream holds, read as hayro reads them.

use std::ops::Range;

use hayro_syntax::object::Stream;
use hayro_syntax::reader::{Reader, ReaderExt as _};

/// The number of an object in an object stream, and its place there, if hayro finds it.
pub(super) type Member = (u32, Option<Range<usize>>);

/// What object stream `stream`, decoded to `data`, holds.
pub(super) fn members(stream: &Stream<'_>, data: &[u8]) -> Option<Vec<Member>> {
    let count = stream.dict().get::<usize>(b"N")?;
    let first = stream.dict().get::<usize>(b"First")?;
    let mut header = Reader::new(data.get(..first)?);
    let mut members = Vec::new();
    let mut last = None;
    for _ in 0..count {
        header.skip_white_spaces_and_comments();
        let number = header.read_without_context::<u32>()?;
        header.skip_white_spaces_and_comments();
        let start = first.checked_add(header.read_without_context::<usize>()?);
        // One that does not start past the others is none.
        let start = start.filter(|at| *at < data.len() && last.is_none_or(|last| *at > last));
        last = start.or(last);
        members.push((number, start.map(|start| start..data.len())));
    }
    let mut end = data.len();
    for (_, place) in members.iter_mut().rev() {
        let Some(start) = place.take().map(|place| place.start) else {
            continue;
        };
        let mut member = Reader::new(data.get(start..end)?);
        member.skip_white_spaces_and_comments();
        if !member.at_end() {
            *place = Some(start.saturating_add(member.offset())..end);
        }
        end = start;
    }
    Some(members)
}
