//! What images, shadings, patterns and graphics states make the interpreter read and draw.

use hayro_syntax::content::Instruction;
use hayro_syntax::object::{Array, Dict, Name, Object, Stream};
use hayro_syntax::page::Resources;

use super::streams::side;
use super::text::Text;
use super::walker::reading;
use super::work::as_u64;
use super::{Walker, exceeded};
use crate::error::Result;

impl<'a> Walker<'a> {
    /// Check the period of a dash pattern.
    pub(super) fn dashes(&mut self, dashes: &Array<'_>) -> Result<()> {
        let period: f64 = dashes
            .iter::<f64>()
            .filter(|v| v.is_finite())
            .map(f64::abs)
            .sum();
        if period > 0.0 {
            let shortest = self.peaks.dash_period.map_or(period, |p| p.min(period));
            self.peaks.dash_period = Some(shortest);
            if period < self.limits.min_dash_period {
                return Err(exceeded("min_dash_period"));
            }
        }
        Ok(())
    }

    pub(super) fn xobject(
        &mut self,
        xobject: &Stream<'a>,
        resources: &Resources<'a>,
        text: &Text<'a>,
    ) -> Result<u64> {
        match xobject.dict().get::<Name<'a>>(b"Subtype").as_deref() {
            Some(b"Image") => {
                self.image(xobject)?;
                let spaces: [&[u8]; 2] = [b"CS", b"ColorSpace"];
                let mut cost = self.shown_in(xobject.dict())?.saturating_add(1);
                cost = cost.saturating_add(self.spaces(xobject.dict(), &spaces, resources)?);
                for key in spaces {
                    let space = xobject.dict().get::<Name<'a>>(key);
                    cost = cost.saturating_add(self.named_space(space.as_ref(), resources)?);
                }
                for key in [&b"SMask"[..], b"Mask"] {
                    if let Some(mask) = xobject.dict().get::<Stream<'a>>(key) {
                        self.image(&mask)?;
                        cost = cost.saturating_add(self.spaces(mask.dict(), &spaces, resources)?);
                    }
                }
                Ok(cost)
            }
            Some(b"Form") => self.form(xobject, resources, text),
            _ => {
                // Another reader may draw it.
                self.record(xobject);
                Ok(0)
            }
        }
    }

    /// The images `instruction`, a `BI`, has.
    pub(super) fn written_images(
        &mut self,
        instruction: &Instruction<'_, '_>,
        resources: &Resources<'a>,
    ) -> Result<u64> {
        let mut cost = 0;
        for operand in instruction.operands() {
            if let Object::Stream(image) = operand {
                self.image(image)?;
                let space = image.dict().get::<Name<'_>>(b"CS");
                let space = space.or_else(|| image.dict().get(b"ColorSpace"));
                cost = self.named_space(space.as_ref(), resources)?.max(cost);
                self.record_spaces_under(image.dict(), &[b"CS", b"ColorSpace"], resources)?;
            }
        }
        Ok(cost)
    }

    /// An image: its pixels, then what its data decodes to, up to eight bytes a pixel.
    pub(super) fn image(&mut self, image: &Stream<'_>) -> Result<()> {
        self.record(image);
        if self.drawn.is_some() {
            // To know what the pages draw, no image is decoded.
            return Ok(());
        }
        let dict = image.dict();
        let width = side(dict, b"W", b"Width").unwrap_or(0);
        let height = side(dict, b"H", b"Height").unwrap_or(0);
        let pixels = u64::from(width) * u64::from(height);
        self.peaks.image_pixels = self.peaks.image_pixels.max(pixels);
        if pixels > self.limits.max_image_pixels {
            return Err(exceeded("max_image_pixels"));
        }
        self.stream(
            image,
            self.limits.max_stream_bytes.max(pixels.saturating_mul(8)),
        )
    }

    pub(super) fn shading(
        &mut self,
        shading: &Object<'a>,
        resources: &Resources<'a>,
    ) -> Result<u64> {
        let dict = match shading {
            Object::Dict(dict) => dict,
            Object::Stream(mesh) => mesh.dict(),
            _ => return Ok(1),
        };
        self.record_spaces_of_shading(shading, resources)?;
        // hayro keeps what it makes of these.
        self.streams_under(dict, &[b"ColorSpace", b"CS", b"Function"])?;
        let Object::Stream(mesh) = shading else {
            return Ok(1);
        };
        self.stream(mesh, self.limits.max_stream_bytes)?;
        let mut bytes = 0;
        if let Ok(data) = mesh.decoded_data() {
            bytes = as_u64(data.len());
            self.read(data.len())?;
            self.peaks.mesh_bytes = self.peaks.mesh_bytes.max(bytes);
            if bytes > self.limits.max_mesh_bytes {
                return Err(exceeded("max_mesh_bytes"));
            }
        }
        // Its triangles are drawn each time.
        Ok(reading(bytes).saturating_add(1))
    }

    pub(super) fn pattern(
        &mut self,
        pattern: &Object<'a>,
        resources: &Resources<'a>,
    ) -> Result<u64> {
        match pattern {
            Object::Stream(tiling) => self.started(tiling, resources),
            Object::Dict(shading_pattern) => match shading_pattern.get::<Object<'a>>(b"Shading") {
                Some(shading) => self.shading(&shading, resources),
                None => Ok(0),
            },
            _ => Ok(0),
        }
    }

    pub(super) fn graphics_state(
        &mut self,
        state: &Dict<'a>,
        resources: &Resources<'a>,
    ) -> Result<u64> {
        let dashes = state.get::<Array<'a>>(b"D");
        if let Some(Object::Array(dashes)) = dashes.and_then(|d| d.iter::<Object<'a>>().next()) {
            self.dashes(&dashes)?;
        }
        // The functions are made again each time.
        let mut read = self.streams_under(state, &[b"TR", b"TR2"])?.all;
        let mut drawn = 0;
        if let Some(mask) = state.get::<Dict<'a>>(b"SMask") {
            read = read.saturating_add(self.streams_under(&mask, &[b"TR"])?.all);
            if let Some(group) = mask.get::<Stream<'a>>(b"G") {
                drawn = self.started(&group, resources)?;
            }
        }
        Ok(reading(read).saturating_add(drawn))
    }
}
