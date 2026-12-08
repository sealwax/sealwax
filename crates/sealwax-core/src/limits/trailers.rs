//! What hayro reads to choose among the trailers of a damaged file: for each, the catalog it names,
//! and the whole object stream that one is in.

use std::collections::HashMap;

use hayro_syntax::object::ObjectIdentifier;

use super::exceeded;
use super::members::members;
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
            let (Some(stream), Some(number)) = (self.stream_at(*start)?, number) else {
                continue;
            };
            let Ok(data) = stream.decoded_data() else {
                continue;
            };
            for (member, place) in members(&stream, &data).unwrap_or_default() {
                if place.is_some() && catalogs.contains_key(&member) {
                    holders.insert(member, *number);
                }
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
