//! What images, shadings, patterns and graphics states make the interpreter read and draw.

use hayro_syntax::object::{Array, Dict, Name, Object, Stream};
use hayro_syntax::page::Resources;

use super::streams::side;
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
    ) -> Result<u64> {
        match xobject.dict().get::<Name<'a>>(b"Subtype").as_deref() {
            Some(b"Image") => {
                self.image(xobject)?;
                let spaces: [&[u8]; 2] = [b"CS", b"ColorSpace"];
                self.streams_under(xobject.dict(), &spaces)?;
                for key in spaces {
                    let space = xobject.dict().get::<Name<'a>>(key);
                    self.named_space(space.as_deref(), resources)?;
                }
                for key in [&b"SMask"[..], b"Mask"] {
                    if let Some(mask) = xobject.dict().get::<Stream<'a>>(key) {
                        self.image(&mask)?;
                        self.streams_under(mask.dict(), &spaces)?;
                    }
                }
                Ok(1)
            }
            Some(b"Form") => self.form(xobject, Some(resources)),
            _ => Ok(0),
        }
    }

    /// An image: its pixels, then what its data decodes to, up to eight bytes a pixel.
    pub(super) fn image(&mut self, image: &Stream<'_>) -> Result<()> {
        self.record(image);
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

    pub(super) fn shading(&mut self, shading: &Object<'a>) -> Result<u64> {
        let dict = match shading {
            Object::Dict(dict) => dict,
            Object::Stream(mesh) => mesh.dict(),
            _ => return Ok(1),
        };
        self.streams_under(dict, &[b"ColorSpace", b"CS", b"Function"])?;
        let Object::Stream(mesh) = shading else {
            return Ok(1);
        };
        self.stream(mesh, self.limits.max_stream_bytes)?;
        if let Ok(data) = mesh.decoded_data() {
            let bytes = u64::try_from(data.len()).unwrap_or(u64::MAX);
            self.peaks.mesh_bytes = self.peaks.mesh_bytes.max(bytes);
            if bytes > self.limits.max_mesh_bytes {
                return Err(exceeded("max_mesh_bytes"));
            }
        }
        Ok(1)
    }

    pub(super) fn pattern(
        &mut self,
        pattern: &Object<'a>,
        resources: &Resources<'a>,
    ) -> Result<u64> {
        match pattern {
            Object::Stream(tiling) => self.form(tiling, Some(resources)),
            Object::Dict(shading_pattern) => match shading_pattern.get::<Object<'a>>(b"Shading") {
                Some(shading) => self.shading(&shading),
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
        self.streams_under(state, &[b"TR", b"TR2"])?;
        let Some(mask) = state.get::<Dict<'a>>(b"SMask") else {
            return Ok(0);
        };
        self.streams_under(&mask, &[b"TR"])?;
        match mask.get::<Stream<'a>>(b"G") {
            Some(group) => self.form(&group, Some(resources)),
            None => Ok(0),
        }
    }
}
