//! What hayro reads to choose among the trailers of a damaged file: for each, the catalog it names,
//! and the whole object stream that one is in.

use std::collections::HashMap;

use hayro_syntax::object::{ObjectIdentifier, Stream};
use hayro_syntax::reader::{Reader, ReaderExt as _};

use super::exceeded;
use super::repair::Found;
use super::structure::{MAX_AGAIN, Structure, dictionary_of};
use super::work::as_u64;
use crate::error::Result;

impl Structure<'_> {
    /// Check what the trailers `found` make hayro read.
    pub(super) fn trailers(&mut self, found: &Found) -> Result<()> {
        let mut bytes: u64 = 0;
        let mut held = HashMap::new();
        for (catalog, trailers) in &found.catalogs {
            if let Some(place) = found.objects.get(catalog) {
                bytes = bytes.saturating_add(trailers.saturating_mul(as_u64(place.len())));
            } else if catalog.gen_number == 0 {
                held.insert(catalog.obj_number, *trailers);
            }
        }
        let largest = self.sizes.values().copied().max().unwrap_or(0);
        let at_most = held.values().sum::<u64>().saturating_mul(largest);
        if bytes.saturating_add(at_most) > MAX_AGAIN {
            for (number, holder) in self.holders(found, &held)? {
                let trailers = held.get(&number).copied().unwrap_or(0);
                let size = self.size_of(found, holder);
                bytes = bytes.saturating_add(trailers.saturating_mul(size));
            }
        }
        if bytes > MAX_AGAIN {
            return Err(exceeded("trailers"));
        }
        Ok(())
    }

    /// The object stream hayro looks for each of `catalogs` in: the last one that has it.
    fn holders(
        &mut self,
        found: &Found,
        catalogs: &HashMap<u32, u64>,
    ) -> Result<HashMap<u32, u32>> {
        let mut holders = HashMap::new();
        for (start, number) in &found.typed {
            self.limits.check_time()?;
            if let (Some(stream), Some(number)) = (self.stream_at(*start)?, number) {
                let members = members(&stream).into_iter();
                let catalogs = members.filter(|member| catalogs.contains_key(member));
                holders.extend(catalogs.map(|catalog| (catalog, *number)));
            }
        }
        Ok(holders)
    }

    /// What object stream `number` decodes to.
    fn size_of(&self, found: &Found, number: u32) -> u64 {
        let place = found.objects.get(&ObjectIdentifier::new(number, 0));
        let dict = place.and_then(|place| dictionary_of(self.data, place.start));
        dict.and_then(|dict| self.sizes.get(&dict).copied())
            .unwrap_or(0)
    }
}

/// The numbers of the objects hayro finds in object stream `stream`.
fn members(stream: &Stream<'_>) -> Vec<u32> {
    let number = |key: &[u8]| stream.dict().get::<usize>(key);
    let (Some(count), Some(first), Ok(data)) =
        (number(b"N"), number(b"First"), stream.decoded_data())
    else {
        return Vec::new();
    };
    let mut header = Reader::new(data.get(..first).unwrap_or_default());
    let mut members: Vec<(u32, usize)> = Vec::new();
    for _ in 0..count {
        header.skip_white_spaces_and_comments();
        let Some(number) = header.read_without_context::<u32>() else {
            return Vec::new();
        };
        header.skip_white_spaces_and_comments();
        let Some(offset) = header.read_without_context::<usize>() else {
            return Vec::new();
        };
        // One that does not start past the others is none.
        let start = first.saturating_add(offset);
        if start < data.len() && members.last().is_none_or(|(_, last)| start > *last) {
            members.push((number, start));
        }
    }
    let mut end = data.len();
    let mut found = Vec::new();
    for (number, start) in members.into_iter().rev() {
        let mut member = Reader::new(data.get(start..end).unwrap_or_default());
        member.skip_white_spaces_and_comments();
        if !member.at_end() {
            found.push(number);
        }
        end = start;
    }
    found
}
