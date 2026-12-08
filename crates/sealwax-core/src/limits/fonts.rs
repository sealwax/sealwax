//! What a font makes the interpreter build, and what drawing its glyphs costs.

use hayro_syntax::object::{Array, Dict, Name, Object, Stream};
use hayro_syntax::page::Resources;

use super::walker::resource_key;
use super::{Walker, exceeded};
use crate::error::Result;

impl<'a> Walker<'a> {
    /// What drawing one glyph of the font graphics state `state` sets costs past the glyph
    /// itself, if it sets one.
    pub(super) fn state_font(
        &mut self,
        state: &Dict<'a>,
        resources: &Resources<'a>,
    ) -> Result<Option<u64>> {
        let set = state.get::<Array<'a>>(b"Font");
        match set.and_then(|set| set.iter::<Object<'a>>().next()) {
            Some(Object::Dict(font)) => self.font(&font, resources).map(Some),
            _ => Ok(None),
        }
    }

    /// What drawing one glyph of `font` costs past the glyph itself, after checking what the
    /// interpreter would build from it.
    pub(super) fn font(&mut self, font: &Dict<'a>, resources: &Resources<'a>) -> Result<u64> {
        let id = font.obj_id();
        let subtype = font.get::<Name<'a>>(b"Subtype");
        let inherits =
            subtype.as_deref() == Some(b"Type3") && font.get::<Dict<'a>>(b"Resources").is_none();
        let key = id.map(|id| (id, inherits.then(|| resource_key(resources))));
        if let Some(cost) = key.and_then(|key| self.fonts.get(&key)) {
            return Ok(*cost);
        }
        let bound = self.limits.max_stream_bytes;
        for key in [&b"ToUnicode"[..], b"Encoding"] {
            if let Some(cmap) = font.get::<Stream<'a>>(key) {
                self.stream(&cmap, bound)?;
            }
        }
        let descendant = font
            .get::<Array<'a>>(b"DescendantFonts")
            .and_then(|fonts| fonts.iter::<Dict<'a>>().next());
        let described = descendant.as_ref().unwrap_or(font);
        if let Some(descriptor) = described.get::<Dict<'a>>(b"FontDescriptor") {
            for key in [&b"FontFile"[..], b"FontFile2", b"FontFile3"] {
                if let Some(program) = descriptor.get::<Stream<'a>>(key) {
                    self.stream(&program, bound)?;
                }
            }
        }
        let cost = match subtype.as_deref() {
            Some(b"Type0") => {
                if let Some(descendant) = &descendant {
                    for (key, values) in [(&b"W"[..], 1), (b"W2", 3)] {
                        if let Some(widths) = descendant.get::<Array<'a>>(key) {
                            self.widths(&widths, values)?;
                        }
                    }
                }
                0
            }
            Some(b"Type3") => {
                let own = font.get::<Dict<'a>>(b"Resources").map(Resources::new);
                let mut most = 0;
                if let Some(procedures) = font.get::<Dict<'a>>(b"CharProcs") {
                    for key in procedures.keys() {
                        self.tick()?;
                        if let Some(procedure) = procedures.get::<Stream<'a>>(key.as_ref()) {
                            most = most.max(
                                self.form(&procedure, Some(own.as_ref().unwrap_or(resources)))?,
                            );
                        }
                    }
                }
                most
            }
            _ => 0,
        };
        if let Some(key) = key {
            self.fonts.insert(key, cost);
        }
        Ok(cost)
    }

    /// A CID font's `/W` or `/W2`: `c [...]` entries, or `first last` ranges followed by
    /// `values` numbers (one for `/W`, three for `/W2`).
    fn widths(&mut self, widths: &Array<'a>, values: usize) -> Result<()> {
        let entries: Vec<Object<'a>> = widths.iter::<Object<'a>>().collect();
        let mut at = 0;
        while at < entries.len() {
            self.tick()?;
            match (entries.get(at), entries.get(at + 1)) {
                (Some(Object::Number(_)), Some(Object::Array(_))) => at += 2,
                (Some(Object::Number(first)), Some(Object::Number(last))) => {
                    let span = last.as_f64() - first.as_f64();
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    let whole = span.clamp(0.0, u64::MAX as f64) as u64;
                    self.peaks.code_range = self.peaks.code_range.max(whole);
                    #[allow(clippy::cast_precision_loss)]
                    if !span.is_finite() || span >= self.limits.max_code_range as f64 {
                        return Err(exceeded("max_code_range"));
                    }
                    at += 2 + values;
                }
                _ => at += 1,
            }
        }
        Ok(())
    }
}
