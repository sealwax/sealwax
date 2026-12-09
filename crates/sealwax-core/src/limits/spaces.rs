//! The colour spaces that others name, kept as the pages are recorded. A colour space, a shading or
//! an image in the file should only name those every reader knows (ISO 32000-1, 8.6.3), and some
//! readers look for the others in the resources of the content.

use hayro_syntax::object::{Array, Dict, Object, Stream};
use hayro_syntax::page::Resources;

use super::Walker;
use super::named::Kind;
use crate::error::Result;

/// The most objects of one colour space looked at: its names come first.
const MAX_LOOKED_AT: usize = 64;

impl<'a> Walker<'a> {
    /// Record the colour spaces entries `keys` of `dict` name.
    pub(super) fn record_spaces_under(
        &mut self,
        dict: &Dict<'_>,
        keys: &[&[u8]],
        resources: &Resources<'a>,
    ) -> Result<()> {
        if self.drawn.is_none() {
            return Ok(());
        }
        for key in keys {
            if let Some(space) = dict.get::<Object<'_>>(*key) {
                self.record_spaces_in(&space, resources)?;
            }
        }
        Ok(())
    }

    /// Record the colour spaces `space` names: the one under a palette or a pattern, the alternate
    /// of another.
    pub(super) fn record_spaces_in(
        &mut self,
        space: &Object<'_>,
        resources: &Resources<'a>,
    ) -> Result<()> {
        if self.drawn.is_none() {
            return Ok(());
        }
        let mut pending = vec![space.clone()];
        let mut left = MAX_LOOKED_AT;
        while let Some(object) = pending.pop()
            && left > 0
        {
            left -= 1;
            match object {
                Object::Name(name) => {
                    if !self.record_name(Kind::Space, &name, resources)? {
                        self.need(Kind::Space, &name);
                    }
                }
                Object::Array(parts) => pending.extend(parts_of(&parts)),
                Object::Stream(profile) => {
                    pending.extend(profile.dict().get::<Object<'_>>(b"Alternate"));
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Record the colour spaces `shading` names.
    pub(super) fn record_spaces_of_shading(
        &mut self,
        shading: &Object<'_>,
        resources: &Resources<'a>,
    ) -> Result<()> {
        let dict = match shading {
            Object::Dict(dict) => dict,
            Object::Stream(mesh) => mesh.dict(),
            _ => return Ok(()),
        };
        self.record_spaces_under(dict, &[b"ColorSpace", b"CS"], resources)
    }
}

/// What a colour space written as `parts` may be made of: its first four parts, but for a palette.
fn parts_of<'o>(parts: &Array<'o>) -> Vec<Object<'o>> {
    let parts = parts.iter::<Object<'o>>().take(4);
    let may_name = |part: &Object<'o>| {
        matches!(part, Object::Name(_) | Object::Array(_))
            || matches!(part, Object::Stream(stream) if is_profile(stream))
    };
    parts.filter(may_name).collect()
}

fn is_profile(stream: &Stream<'_>) -> bool {
    stream.dict().contains_key(b"N")
}
