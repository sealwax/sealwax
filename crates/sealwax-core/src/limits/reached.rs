//! The streams a page leads to, bounded before anything decodes them.

use hayro_syntax::object::{Array, Dict, Object, Stream};
use hayro_syntax::page::Resources;

use super::streams::most_bytes;
use super::{Walker, exceeded};
use crate::error::Result;

impl<'a> Walker<'a> {
    /// Check that the streams of a page's content, which hayro joins, decode to at most
    /// [`Limits::max_stream_bytes`] together: one can be named any number of times.
    pub(super) fn contents(&mut self, parts: &Array<'a>) -> Result<()> {
        let bound = self.limits.max_stream_bytes;
        let mut most: u64 = 0;
        for part in parts.filter_iter::<Stream<'a>>() {
            self.tick()?;
            // A blank comes after each.
            most = most.saturating_add(most_bytes(&part)).saturating_add(1);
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
    /// functions of a shading.
    fn streams_in(&mut self, object: Object<'a>) -> Result<()> {
        let mut pending = vec![object];
        while let Some(object) = pending.pop() {
            self.tick()?;
            let dict = match object {
                Object::Array(items) => {
                    pending.extend(items.filter_iter::<Object<'a>>());
                    continue;
                }
                Object::Stream(stream) => {
                    self.stream(&stream, self.limits.max_stream_bytes)?;
                    stream.dict().clone()
                }
                Object::Dict(dict) => dict,
                _ => continue,
            };
            if dict.obj_id().is_none_or(|id| self.inspected.insert(id)) {
                pending.extend(dict.keys().filter_map(|key| dict.get::<Object<'a>>(&*key)));
            }
        }
        Ok(())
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
