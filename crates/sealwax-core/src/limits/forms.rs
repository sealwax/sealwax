//! The contents drawn by others: forms, tiling patterns, glyph procedures and appearances.

use hayro_syntax::object::{Dict, Object, Stream};
use hayro_syntax::page::Resources;

use super::exceeded;
use super::text::{Text, Walked};
use super::walker::{Walker, reading, resource_key, start_of};
use super::work::as_u64;
use crate::error::Result;

/// How deep forms, tiling patterns and glyph procedures may draw one another: reading them nests
/// as deep, and the stack it takes is not bounded otherwise.
const MAX_NESTED: usize = 100;

impl<'a> Walker<'a> {
    /// Appearance `kind` (`/N`, the normal one): a stream, or one stream per state, of which one
    /// is drawn. One without resources has those of its page, `resources`.
    pub(super) fn appearances(
        &mut self,
        appearances: &Dict<'a>,
        kind: &[u8],
        resources: &Resources<'a>,
    ) -> Result<u64> {
        match appearances.get::<Object<'a>>(kind) {
            Some(Object::Stream(stream)) => self.form(&stream, resources, &Text::default()),
            Some(Object::Dict(states)) => {
                let read = self.read(states.data().len())?;
                let key = (start_of(states.data()), resource_key(resources));
                let walked = match self.choices.get(&key).copied() {
                    Some(walked) => walked,
                    None => {
                        let walked = self.apart(|walker| walker.dearest(&states, resources))?;
                        self.choices.insert(key, walked);
                        walked
                    }
                };
                self.draws(&walked, &Text::default());
                Ok(walked.cost.saturating_add(read))
            }
            _ => Ok(0),
        }
    }

    /// What drawing the one of the appearances `states` that costs most does.
    fn dearest(&mut self, states: &Dict<'a>, resources: &Resources<'a>) -> Result<u64> {
        let mut most = 0;
        for key in states.keys() {
            self.tick()?;
            if let Some(stream) = states.get::<Stream<'a>>(key.as_ref()) {
                most = most.max(self.form(&stream, resources, &Text::default())?);
            }
        }
        Ok(most)
    }

    /// A form, a tiling pattern or an appearance: content drawn with its own resources, or with
    /// `inherited`, those of what draws it, when it has none; for a form, while `text` is set.
    pub(super) fn form(
        &mut self,
        stream: &Stream<'a>,
        inherited: &Resources<'a>,
        text: &Text<'a>,
    ) -> Result<u64> {
        self.record(stream);
        let start = start_of(stream.dict().data());
        let read = self.read_resources(stream, start)?;
        let around = read.is_none().then(|| resource_key(inherited));
        let font = text.place();
        // One that shows no text in the font it starts with is the same in any.
        let known = [None, font].into_iter().find_map(|with| {
            let key = (start, around, with);
            let walked = self.costs.get(&key)?;
            (with == font || !walked.inherits_font).then_some((key, *walked))
        });
        let (key, walked) = match known {
            Some(known) => known,
            None => {
                let Some(walked) = self.new_form(stream, inherited, text)? else {
                    return Ok(0);
                };
                let key = (start, around, font.filter(|_| walked.inherits_font));
                self.costs.insert(key, walked);
                self.end_needs(key);
                (key, walked)
            }
        };
        self.record_needs(&key, inherited)?;
        self.draws(&walked, text);
        Ok(walked.cost.saturating_add(read.unwrap_or(0)))
    }

    /// As [`Walker::form`], for what hayro starts anew to interpret: a pattern, the group of a soft
    /// mask, a glyph.
    pub(super) fn started(
        &mut self,
        stream: &Stream<'a>,
        inherited: &Resources<'a>,
    ) -> Result<u64> {
        let drawn = self.form(stream, inherited, &Text::default())?;
        Ok(drawn.saturating_add(self.start()))
    }

    /// What hayro reading the resources of `stream`, which starts at `start`, costs each time it is
    /// drawn, if it has its own.
    fn read_resources(&mut self, stream: &Stream<'a>, start: usize) -> Result<Option<u64>> {
        if let Some(read) = self.own_resources.get(&start) {
            return Ok(*read);
        }
        let read = match stream.dict().get::<Dict<'a>>(b"Resources") {
            Some(own) => Some(self.read(own.data().len())? / 4),
            None => None,
        };
        self.own_resources.insert(start, read);
        Ok(read)
    }

    /// As [`Walker::form`], for one not walked yet. None when it is being recorded already.
    fn new_form(
        &mut self,
        stream: &Stream<'a>,
        inherited: &Resources<'a>,
        text: &Text<'a>,
    ) -> Result<Option<Walked>> {
        if self.open.len() >= MAX_NESTED {
            return Err(exceeded("forms in forms"));
        }
        let id = stream.dict().obj_id();
        if let Some(id) = id
            && !self.open.insert(id)
        {
            // Nothing is drawn from what is recorded.
            return match self.drawn {
                Some(_) => Ok(None),
                None => Err(exceeded("forms drawing themselves")),
            };
        }
        self.start_needs();
        let own = stream.dict().get::<Dict<'a>>(b"Resources");
        let own = own.map(Resources::new);
        let resources = own.as_ref().unwrap_or(inherited);
        let walked = self.apart(|walker| walker.form_content(stream, resources, text))?;
        if let Some(id) = id {
            self.open.remove(&id);
        }
        Ok(Some(walked))
    }

    fn form_content(
        &mut self,
        stream: &Stream<'a>,
        resources: &Resources<'a>,
        text: &Text<'a>,
    ) -> Result<u64> {
        let mut aside = self.shown_in(stream.dict())?;
        if let Some(group) = stream.dict().get::<Dict<'a>>(b"Group") {
            aside = aside.saturating_add(self.spaces(&group, &[b"CS"], resources)?);
        }
        self.stream(stream, self.limits.max_stream_bytes)?;
        // What does not decode, the interpreter does not draw either.
        let cost = if let Ok(data) = stream.decoded_data() {
            self.peaks.stream_bytes = self.peaks.stream_bytes.max(as_u64(data.len()));
            self.content(&data, resources, text)?
        } else {
            self.record_doubt(resources)?;
            0
        };
        let read = reading(as_u64(stream.raw_data().len()));
        self.add(cost, read.saturating_add(aside))
    }
}
