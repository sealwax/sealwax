//! What a font makes the interpreter build, and what drawing its glyphs costs.

use hayro_syntax::object::{Array, Dict, Name, Object, Stream};
use hayro_syntax::page::Resources;

use super::text::{Text, is_type3};
use super::walker::{resource_key, start_of};
use super::{Walker, exceeded};
use crate::error::Result;

impl<'a> Walker<'a> {
    /// What drawing one glyph of `font` costs past the glyph itself, after checking what the
    /// interpreter would build from it.
    pub(super) fn font(&mut self, font: &Dict<'a>, resources: &Resources<'a>) -> Result<u64> {
        let inherits = is_type3(font) && font.get::<Dict<'a>>(b"Resources").is_none();
        let key = (
            start_of(font.data()),
            inherits.then(|| resource_key(resources)),
            None,
        );
        let walked = match self.fonts.get(&key).copied() {
            Some(walked) => walked,
            None => {
                self.start_needs();
                let walked = self.apart(|walker| walker.glyphs(font, resources))?;
                self.fonts.insert(key, walked);
                self.end_needs(key);
                walked
            }
        };
        self.record_needs(&key, resources)?;
        self.draws(&walked, &Text::default());
        Ok(walked.cost)
    }

    /// As [`Walker::font`], for one not seen yet.
    fn glyphs(&mut self, font: &Dict<'a>, resources: &Resources<'a>) -> Result<u64> {
        self.streams_under(
            font,
            &[
                b"ToUnicode",
                b"Encoding",
                b"DescendantFonts",
                b"FontDescriptor",
            ],
        )?;
        Ok(match font.get::<Name<'a>>(b"Subtype").as_deref() {
            Some(b"Type0") => {
                let descendants = font.get::<Array<'a>>(b"DescendantFonts");
                if let Some(descendant) = descendants.and_then(|d| d.iter::<Dict<'a>>().next()) {
                    for (key, values) in [(&b"W"[..], 1), (b"W2", 3)] {
                        if let Some(widths) = descendant.get::<Array<'a>>(key) {
                            self.widths(&widths, values)?;
                        }
                    }
                }
                0
            }
            // Those shown are walked when they are.
            Some(b"Type3") if self.drawn.is_some() => 0,
            Some(b"Type3") => {
                let own = font.get::<Dict<'a>>(b"Resources").map(Resources::new);
                let mut most = 0;
                if let Some(procedures) = font.get::<Dict<'a>>(b"CharProcs") {
                    for key in procedures.keys() {
                        self.tick()?;
                        if let Some(procedure) = procedures.get::<Stream<'a>>(key.as_ref()) {
                            let resources = own.as_ref().unwrap_or(resources);
                            most = most.max(self.form(&procedure, resources, &Text::default())?);
                        }
                    }
                }
                most
            }
            _ => 0,
        })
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

/// The font graphics state `state` sets, if it sets one: none without a size.
pub(super) fn state_font<'a>(state: &Dict<'a>) -> Option<Dict<'a>> {
    let set = state.get::<Array<'a>>(b"Font")?;
    let mut items = set.iter::<Object<'a>>();
    let font = items.next()?.into_dict()?;
    matches!(items.next()?, Object::Number(_)).then_some(font)
}
