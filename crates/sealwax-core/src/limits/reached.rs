//! The streams a page leads to, bounded before anything decodes them.

use std::collections::{HashMap, HashSet};

use hayro_syntax::object::{Array, Dict, Name, Object, Stream};
use hayro_syntax::page::Resources;

use super::named::{Kind, written};
use super::streams::most_bytes;
use super::walker::start_of;
use super::work::as_u64;
use super::{Walker, exceeded};
use crate::error::Result;

/// The bytes an object and what it leads to take to read.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Led {
    pub(super) all: u64,
    /// Those of `all` read again each time: hayro keeps what it makes of the other streams, but for
    /// the functions.
    pub(super) again: u64,
}

impl Led {
    fn add(&mut self, bytes: u64) {
        self.all = self.all.saturating_add(bytes);
        self.again = self.again.saturating_add(bytes);
    }
}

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
            // What says what it is is read each time too.
            let written = part.dict().data().len();
            self.read(written)?;
            let size = |part: &Stream<'a>| {
                let holds = as_u64(part.raw_data().len().saturating_add(written));
                (holds, most_bytes(part))
            };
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
    /// functions of a shading, the programs and the maps of a font. Returns the bytes reading it
    /// all takes.
    pub(super) fn streams_in(&mut self, object: Object<'a>) -> Result<Led> {
        let Some(root) = place(&object) else {
            return Ok(Led::default());
        };
        if let Some(led) = self.led.get(&root) {
            return Ok(*led);
        }
        let mut led = Led::default();
        let mut seen = HashSet::new();
        // An item at a time: an array may have millions.
        let mut pending: Vec<Box<dyn Iterator<Item = Object<'a>> + 'a>> =
            vec![Box::new(std::iter::once(object))];
        while let Some(items) = pending.last_mut() {
            let Some(object) = items.next() else {
                pending.pop();
                continue;
            };
            self.tick()?;
            let Some(written) = written(&object) else {
                // The palette of a colour space.
                if let Object::String(text) = &object {
                    led.add(as_u64(text.as_bytes().len()));
                }
                continue;
            };
            // Only what holds a reference leads to others, and what is short is read again.
            if (written.len() >= 64 || written.contains(&b'R'))
                && !place(&object).is_some_and(|place| seen.insert(place))
            {
                continue;
            }
            self.read(written.len())?;
            led.add(as_u64(written.len()));
            let dict = match object {
                Object::Array(items) => {
                    pending.push(Box::new(items.filter_iter::<Object<'a>>()));
                    continue;
                }
                Object::Stream(stream) => {
                    self.stream(&stream, self.most_for(stream.dict()))?;
                    let kept = kept_bytes(&stream);
                    if stream.dict().contains_key(b"FunctionType") {
                        led.add(kept);
                    } else {
                        led.all = led.all.saturating_add(kept);
                    }
                    stream.dict().clone()
                }
                Object::Dict(dict) => dict,
                _ => continue,
            };
            pending.push(Box::new(values(&dict).into_iter()));
        }
        self.led.insert(root, led);
        Ok(led)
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

    /// Check the streams entries `keys` of `dict` lead to, as [`Walker::streams_in`].
    pub(super) fn streams_under(&mut self, dict: &Dict<'a>, keys: &[&[u8]]) -> Result<Led> {
        let mut led = Led::default();
        for key in keys {
            if let Some(object) = dict.get::<Object<'a>>(key) {
                let more = self.streams_in(object)?;
                led.all = led.all.saturating_add(more.all);
                led.again = led.again.saturating_add(more.again);
            }
        }
        Ok(led)
    }

    /// What making the colour spaces entries `keys` of `dict` are costs each time.
    pub(super) fn spaces(
        &mut self,
        dict: &Dict<'a>,
        keys: &[&[u8]],
        resources: &Resources<'a>,
    ) -> Result<u64> {
        self.record_spaces_under(dict, keys, resources)?;
        let again = self.streams_under(dict, keys)?.again;
        self.read(usize::try_from(again).unwrap_or(usize::MAX))
    }

    /// Check the streams of the colour space `resources` call `name`, and tell what making it
    /// costs.
    pub(super) fn named_space(
        &mut self,
        name: Option<&Name<'_>>,
        resources: &Resources<'a>,
    ) -> Result<u64> {
        let (Some(space), _) = self.named(Kind::Space, name, resources)? else {
            return Ok(0);
        };
        self.record_spaces_in(&space, resources)?;
        let again = self.streams_in(space)?.again;
        self.read(usize::try_from(again).unwrap_or(usize::MAX))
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

/// The bytes the interpreter reads or keeps of `stream`, one within bounds: what a function decodes
/// to, four bytes for each sample. The rest is decoded once.
fn kept_bytes(stream: &Stream<'_>) -> u64 {
    let dict = stream.dict();
    let samples = match dict.get::<u8>(b"FunctionType") {
        Some(0) => 32 / u64::from(dict.get::<u8>(b"BitsPerSample").unwrap_or(8).clamp(1, 32)),
        Some(_) => 1,
        None => return as_u64(stream.raw_data().len()),
    };
    let decoded = stream.decoded_data().map_or(0, |data| as_u64(data.len()));
    decoded.saturating_mul(samples)
}

/// Where `object` is, when it holds others. An array (`true`) may start where what it holds does.
fn place(object: &Object<'_>) -> Option<(bool, usize)> {
    let written = written(object)?;
    Some((matches!(object, Object::Array(_)), start_of(written)))
}

/// The values of `dict` that lead to a stream hayro decodes: not the widths of a font, which may be
/// thousands.
fn values<'a>(dict: &Dict<'a>) -> Vec<Object<'a>> {
    let widths: [&[u8]; 3] = [b"W", b"W2", b"Widths"];
    dict.keys()
        .filter(|key| !widths.contains(&&**key))
        .filter_map(|key| dict.get::<Object<'a>>(&*key))
        .filter(|value| written(value).is_some())
        .collect()
}
