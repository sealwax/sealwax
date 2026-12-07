//! Pages rendered to pixels.

use pyo3::prelude::*;
use pyo3::types::PyBytes;

use crate::document::Document;
use crate::errors::{Failure, run};

/// How to render: `clip` as `(x, y, width, height)`.
fn render_options(
    scale: f64,
    quarter_turns: i32,
    clip: Option<(u32, u32, u32, u32)>,
) -> pdf::raster::RenderOptions {
    let options = pdf::raster::RenderOptions::new(scale).quarter_turns(quarter_turns);
    match clip {
        Some((x, y, width, height)) => options.clip(pdf::raster::Clip {
            x,
            y,
            width,
            height,
        }),
        None => options,
    }
}

#[pymethods]
impl Document {
    /// Page `page_index` (from 0) rendered as a reader shows it (annotations and field values
    /// included), as PNG bytes: 8-bit RGB without alpha, over white. The image covers the crop
    /// box as shown (rotated, then turned `quarter_turns` more quarter turns clockwise), at
    /// `scale` pixels per point (150 / 72 for 150 dpi): its sides are the shown crop box's times
    /// `scale`, rounded up as PyMuPDF and PDFium size their images. A document modified since it
    /// was opened (a field filled) is rendered as it stands, saved and read again once until it
    /// changes again. Past `Limits.max_render_pixels` (or a side of 65,535 pixels),
    /// `PdfLimitError` with `limit` "max_render_pixels"; when drawing the page so would take more
    /// than `Limits.max_render_bytes`, with "max_render_bytes"; past the deadline,
    /// `PdfTimeoutError`;
    /// `ValueError` for a scale that is not a positive number, a page the document does not
    /// have, or a `clip` not within the page's image. `clip`, `(x, y, width, height)` in pixels
    /// of the whole page's image (from its top-left corner), renders that part alone, its pixels
    /// those of the whole image there (to rounding): a tile of a zoomed page; the bound counts
    /// its pixels.
    #[pyo3(signature = (page_index, scale, quarter_turns = 0, *, clip = None))]
    fn render_png<'py>(
        &self,
        py: Python<'py>,
        page_index: usize,
        scale: f64,
        quarter_turns: i32,
        clip: Option<(u32, u32, u32, u32)>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let inner = &self.inner;
        let png = run(py, || {
            let options = render_options(scale, quarter_turns, clip);
            match pdf::raster::render(inner, page_index, &options, &|| false)? {
                Some(raster) => Ok(raster.png()?),
                None => Err(Failure::Value("rendering cancelled".to_owned())),
            }
        })?;
        Ok(PyBytes::new(py, &png))
    }

    /// Page `page_index` rendered as `render_png` renders it, as raw pixels: `(width, height,
    /// pixels)`, `pixels` holding 4 bytes per pixel (red, green, blue, alpha), row by row from
    /// the top, opaque over white.
    #[pyo3(signature = (page_index, scale, quarter_turns = 0, *, clip = None))]
    fn render_rgba<'py>(
        &self,
        py: Python<'py>,
        page_index: usize,
        scale: f64,
        quarter_turns: i32,
        clip: Option<(u32, u32, u32, u32)>,
    ) -> PyResult<(u32, u32, Bound<'py, PyBytes>)> {
        let inner = &self.inner;
        let raster = run(py, || {
            let options = render_options(scale, quarter_turns, clip);
            pdf::raster::render(inner, page_index, &options, &|| false)?
                .ok_or_else(|| Failure::Value("rendering cancelled".to_owned()))
        })?;
        Ok((
            raster.width,
            raster.height,
            PyBytes::new(py, &raster.pixels),
        ))
    }
}
