//! The streams a page leads to, bounded before anything decodes them.

use std::collections::HashMap;

use hayro_syntax::object::{Array, Dict, Object, Stream};
use hayro_syntax::page::Resources;

use super::streams::most_bytes;
use super::walker::start_of;
use super::work::as_u64;
use super::{Walker, exceeded};
use crate::error::Result;

impl<'a> Walker<'a> {
    /// Check that the streams of a page's content, which hayro joins, hold and decode to at most
    /// [`Limits::max_stream_bytes`](super::Limits::max_stream_bytes) together: one can be named
    /// any number of times.
    pub(super) fn contents(&mut self, parts: &Array<'a>) -> Result<()> {
        let bound = self.limits.max_stream_bytes;
        // What each holds, and the most it may decode to. A blank comes after each.
        let mut sizes = HashMap::new();
        let (mut held, mut most): (u64, u64) = (0, 0);
        for part in parts.filter_iter::<Stream<'a>>() {
            self.tick()?;
            let size = |part: &Stream<'a>| (as_u64(part.raw_data().len()), most_bytes(part));
            let (holds, may_hold) = match part.dict().obj_id() {
                Some(id) => *sizes.entry(id).or_insert_with(|| size(&part)),
                None => size(&part),
            };
            held = held.saturating_add(holds).saturating_add(1);
            most = most.saturating_add(may_hold.max(holds)).saturating_add(1);
            if held > bound {
                return Err(exceeded("max_stream_bytes"));
            }
        }
        if most <= bound {
            return Ok(());
        }
        let mut total: u64 = 0;
        for part in parts.filter_iter::<Stream<'a>>() {
            self.tick()?;
            let id = part.dict().obj_id();
            let counted = match id.and_then(|id| self.streams.get(&id)) {
                Some(counted) => *counted,
                None => self.limits.count(&part, bound - total)?,
            };
            if let Some(id) = id {
                self.streams.insert(id, counted);
            }
            total = total.saturating_add(counted).saturating_add(1);
            if total > bound {
                return Err(exceeded("max_stream_bytes"));
            }
        }
        self.peaks.stream_bytes = self.peaks.stream_bytes.max(total);
        Ok(())
    }

    /// Check the streams `object` leads to: the profile or the palette of a colour space, the
    /// functions of a shading, the programs and the maps of a font.
    fn streams_in(&mut self, object: Object<'a>) -> Result<()> {
        let mut pending = vec![object];
        while let Some(object) = pending.pop() {
            self.tick()?;
            let dict = match object {
                Object::Array(items) => {
                    if self.inspected.insert((false, start_of(items.data()))) {
                        pending.extend(items.filter_iter::<Object<'a>>());
                    }
                    continue;
                }
                Object::Stream(stream) => {
                    self.stream(&stream, self.most_for(stream.dict()))?;
                    stream.dict().clone()
                }
                Object::Dict(dict) => dict,
                _ => continue,
            };
            if self.inspected.insert((true, start_of(dict.data()))) {
                pending.extend(dict.keys().filter_map(|key| dict.get::<Object<'a>>(&*key)));
            }
        }
        Ok(())
    }

    /// The most the stream of `dict` may decode to: the interpreter keeps four bytes for each
    /// sample of a sampled function, which may be of one bit.
    fn most_for(&self, dict: &Dict<'a>) -> u64 {
        let bound = self.limits.max_stream_bytes;
        match dict.get::<u8>(b"BitsPerSample") {
            Some(bits) if dict.get::<u8>(b"FunctionType") == Some(0) => {
                bound.min(bound / 32 * u64::from(bits.clamp(1, 32)))
            }
            _ => bound,
        }
    }

    /// Check the streams entries `keys` of `dict` lead to.
    pub(super) fn streams_under(&mut self, dict: &Dict<'a>, keys: &[&[u8]]) -> Result<()> {
        for key in keys {
            if let Some(object) = dict.get::<Object<'a>>(key) {
                self.streams_in(object)?;
            }
        }
        Ok(())
    }

    /// Check the streams of the colour space `resources` call `name`.
    pub(super) fn named_space(
        &mut self,
        name: Option<&[u8]>,
        resources: &Resources<'a>,
    ) -> Result<()> {
        match name.and_then(|name| resources.color_spaces.get::<Object<'a>>(name)) {
            Some(space) => self.streams_in(space),
            None => Ok(()),
        }
    }

    /// Check that `stream` decodes to at most `at_most` bytes before anything decodes it.
    pub(super) fn stream(&mut self, stream: &Stream<'_>, at_most: u64) -> Result<()> {
        // An image in the content has no number: it is counted each time.
        let id = stream.dict().obj_id();
        let counted = match id.and_then(|id| self.streams.get(&id)) {
            Some(&counted) if counted <= at_most => Some(counted),
            _ => self.limits.check_stream_within(stream, at_most)?,
        };
        if let Some(counted) = counted {
            self.peaks.stream_bytes = self.peaks.stream_bytes.max(counted);
            if let Some(id) = id {
                self.streams.insert(id, counted);
            }
        }
        Ok(())
    }
}
