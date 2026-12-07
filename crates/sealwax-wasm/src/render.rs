//! Pages rendered to pixels.

use js_sys::{Object, Uint8Array};
use wasm_bindgen::prelude::*;

use crate::document::Document;
use crate::errors::{argument, make_error, raster_error};
use crate::values::{bytes, get, set};

/// The rendering options `{ quarterTurns }` describes, at `scale`.
fn render_options(
    scale: f64,
    options: Option<&JsValue>,
) -> Result<sealwax_raster::RenderOptions, JsValue> {
    let mut render = sealwax_raster::RenderOptions::new(scale);
    if let Some(turns) = options.and_then(|o| get(o, "quarterTurns")) {
        match turns.as_f64() {
            Some(n) if n.is_finite() && n.fract() == 0.0 && n.abs() < 1_000_000.0 => {
                #[allow(clippy::cast_possible_truncation)]
                {
                    render = render.quarter_turns(n as i32);
                }
            }
            _ => return Err(argument("quarterTurns must be a whole number")),
        }
    }
    if let Some(clip) = options.and_then(|o| get(o, "clip")) {
        let side = |key: &str| -> Result<u32, JsValue> {
            match get(&clip, key).and_then(|v| v.as_f64()) {
                Some(n)
                    if n.is_finite()
                        && n.fract() == 0.0
                        && (0.0..=f64::from(u32::MAX)).contains(&n) =>
                {
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    Ok(n as u32)
                }
                _ => Err(argument(
                    "clip must be { x, y, width, height }, whole numbers of pixels",
                )),
            }
        };
        render = render.clip(sealwax_raster::Clip {
            x: side("x")?,
            y: side("y")?,
            width: side("width")?,
            height: side("height")?,
        });
    }
    Ok(render)
}

#[wasm_bindgen]
impl Document {
    /// Page `pageIndex` (from 0) rendered as a reader shows it (annotations and field values
    /// included), as PNG bytes: 8-bit RGB over white, the crop box as shown (rotated, then turned
    /// `quarterTurns` more quarter turns clockwise), at `scale` pixels per point, sides rounded
    /// up. A modified document is saved and read again once, until it changes again. `clip`
    /// renders that part of the page's image alone, its pixels those of the whole image there
    /// (to rounding); `maxRenderPixels` counts its pixels. The page is interpreted whole for
    /// each part: render the part the screen shows in one call rather than many small tiles.
    ///
    /// # Errors
    /// A `PdfError` (a `PdfLimitError` past `maxRenderPixels`, or `maxRenderBytes` for what
    /// drawing takes), or a `RangeError` (a `clip` not within the page's image).
    #[wasm_bindgen(js_name = renderPng)]
    pub fn render_png(
        &self,
        page_index: usize,
        scale: f64,
        #[wasm_bindgen(unchecked_optional_param_type = "{ quarterTurns?: number; clip?: Clip }")]
        options: Option<JsValue>,
    ) -> Result<Uint8Array, JsValue> {
        let options = render_options(scale, options.as_ref())?;
        match sealwax_raster::render(&self.inner, page_index, &options, &|| false)
            .map_err(|error| raster_error(&error))?
        {
            Some(raster) => raster
                .png()
                .map(|png| bytes(&png))
                .map_err(|error| raster_error(&error)),
            None => Err(make_error("pdf", "rendering cancelled", None)),
        }
    }

    /// Page `pageIndex` rendered as `renderPng` renders it, as pixels a canvas takes:
    /// `{ width, height, pixels }`, `pixels` a `Uint8ClampedArray` of 4 bytes per pixel (RGBA,
    /// opaque over white) for `new ImageData(pixels, width, height)`. `cancel`, an `Int32Array`
    /// over a `SharedArrayBuffer`, stops the rendering between its steps once its first element
    /// is not 0 (set from another thread with `Atomics.store`): the result is then `null`, and
    /// nothing is drawn. `clip` renders a part of the page, as `renderPng` does: a tile that
    /// leaves the screen is cancelled the same way.
    ///
    /// # Errors
    /// A `PdfError` (a `PdfLimitError` past `maxRenderPixels` or `maxRenderBytes`), or a
    /// `RangeError`.
    #[wasm_bindgen(js_name = renderRgba, unchecked_return_type = "RenderedPage | null")]
    pub fn render_rgba(
        &self,
        page_index: usize,
        scale: f64,
        #[wasm_bindgen(
            unchecked_optional_param_type = "{ quarterTurns?: number; cancel?: Int32Array; clip?: Clip }"
        )]
        options: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let render = render_options(scale, options.as_ref())?;
        let token = options
            .as_ref()
            .and_then(|o| get(o, "cancel"))
            .and_then(|token| token.dyn_into::<js_sys::Int32Array>().ok());
        let cancelled = || {
            token
                .as_ref()
                .is_some_and(|token| js_sys::Atomics::load(token, 0).is_ok_and(|value| value != 0))
        };
        let Some(raster) = sealwax_raster::render(&self.inner, page_index, &render, &cancelled)
            .map_err(|error| raster_error(&error))?
        else {
            return Ok(JsValue::NULL);
        };
        let object = Object::new();
        set(&object, "width", raster.width);
        set(&object, "height", raster.height);
        set(
            &object,
            "pixels",
            js_sys::Uint8ClampedArray::from(raster.pixels.as_slice()),
        );
        Ok(object.into())
    }
}
