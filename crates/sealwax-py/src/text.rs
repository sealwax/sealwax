//! What pages hold, read: words, blocks of text, glyphs, searches, drawings and images.

use std::collections::HashMap;

use pyo3::intern;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList, PyString};

use crate::document::Document;
use crate::errors::run;

type SearchPoint = (f64, f64);

type SearchQuad = (SearchPoint, SearchPoint, SearchPoint, SearchPoint);

fn text_box([x1, y1, x2, y2]: pdf::text::Bounds) -> (f64, f64, f64, f64) {
    (x1, y1, x2, y2)
}

/// A line: its writing direction, its box and its words.
fn line_dict(py: Python<'_>, line: pdf::text::TextLine) -> PyResult<Bound<'_, PyDict>> {
    let item = PyDict::new(py);
    item.set_item("direction", (line.direction[0], line.direction[1]))?;
    item.set_item("bbox", text_box(line.bbox))?;
    item.set_item("words", word_dicts(py, line.words)?)?;
    Ok(item)
}

fn word_dicts(py: Python<'_>, words: Vec<pdf::text::Word>) -> PyResult<Vec<Bound<'_, PyDict>>> {
    words
        .into_iter()
        .map(|word| {
            let item = PyDict::new(py);
            item.set_item(intern!(py, "text"), word.text)?;
            item.set_item(intern!(py, "bbox"), text_box(word.bbox))?;
            item.set_item(intern!(py, "block"), word.block)?;
            item.set_item(intern!(py, "line"), word.line)?;
            item.set_item(intern!(py, "word"), word.word)?;
            Ok(item)
        })
        .collect()
}

/// The extension PyMuPDF gives an image extracted in `format`.
fn image_ext(format: pdf::text::ImageFormat) -> &'static str {
    match format {
        pdf::text::ImageFormat::Jpeg => "jpeg",
        pdf::text::ImageFormat::Jpeg2000 => "jpx",
        _ => "png",
    }
}

#[pymethods]
impl Document {
    /// The straight lines and rectangles page `page_index` (from 0) paints (filled or stroked;
    /// forms included), in its default user space (unrotated, y up): `lines`, each segment of a
    /// path as `(x0, y0, x1, y1)`, the side that closes a subpath included; `rectangles`, each
    /// rectangle whose sides stay along the axes as `(x0, y0, x1, y1)`; `quads`, each rectangle
    /// the transformation turns off the axes, as its four corners. With `annotations`, what
    /// annotations' appearances paint follows (field borders and check boxes among them), as
    /// in MuPDF's drawings.
    #[pyo3(signature = (page_index, annotations = false))]
    fn drawings<'py>(
        &self,
        py: Python<'py>,
        page_index: usize,
        annotations: bool,
    ) -> PyResult<Bound<'py, PyDict>> {
        let inner = &self.inner;
        let found = run(py, || {
            Ok(pdf::text::drawings(inner, page_index, annotations)?)
        })?;
        let dict = PyDict::new(py);
        let lines: Vec<(f64, f64, f64, f64)> = found
            .lines
            .iter()
            .map(|[a, b, c, d]| (*a, *b, *c, *d))
            .collect();
        let rectangles: Vec<(f64, f64, f64, f64)> = found
            .rectangles
            .iter()
            .map(|[a, b, c, d]| (*a, *b, *c, *d))
            .collect();
        let quads: Vec<[(f64, f64); 4]> = found
            .quads
            .iter()
            .map(|corners| corners.map(|[x, y]| (x, y)))
            .collect();
        dict.set_item("lines", lines)?;
        dict.set_item("rectangles", rectangles)?;
        dict.set_item("quads", quads)?;
        Ok(dict)
    }

    /// The images page `page_index` (from 0) draws, in the order of its content, forms included
    /// (an image drawn twice is listed twice; annotations left out): each a dict with `bbox`
    /// (x1, y1, x2, y2, in its default user space), `transform` (the matrix mapping its unit
    /// square there), `width` and `height` (pixels, as stored), `xref` (its object number; None
    /// for an image written in the content), `color_space` ("DeviceRGB", "ICCBased"...; None
    /// when not named), `bits_per_component`, `filters`, `stencil` (a mask painting the fill
    /// colour) and `masked` (a soft mask or a mask).
    fn images<'py>(&self, py: Python<'py>, page_index: usize) -> PyResult<Vec<Bound<'py, PyDict>>> {
        let inner = &self.inner;
        let found = run(py, || Ok(pdf::text::images(inner, page_index)?))?;
        found
            .into_iter()
            .map(|image| {
                let dict = PyDict::new(py);
                let [x1, y1, x2, y2] = image.bbox;
                dict.set_item("bbox", (x1, y1, x2, y2))?;
                let [a, b, c, d, e, f] = image.transform;
                dict.set_item("transform", (a, b, c, d, e, f))?;
                dict.set_item("width", image.width)?;
                dict.set_item("height", image.height)?;
                dict.set_item("xref", image.object.map(|id| id.number))?;
                dict.set_item("color_space", image.color_space)?;
                dict.set_item("bits_per_component", image.bits_per_component)?;
                dict.set_item("filters", image.filters)?;
                dict.set_item("stencil", image.stencil)?;
                dict.set_item("masked", image.masked)?;
                Ok(dict)
            })
            .collect()
    }

    /// The `index`-th image (from 0) of `images(page_index)`: a dict with `ext` ("jpeg", "jpx"
    /// or "png", as PyMuPDF's `extract_image`), `image` (bytes), `width` and `height`. A JPEG or
    /// JPEG 2000 stored without mask, decode array or other filter comes as stored; any other
    /// image as a PNG of its pixels (RGB or gray, its soft mask as alpha; a stencil black where
    /// it paints). `ValueError` for a page or an image the page does not have; `PdfLimitError`
    /// past `max_image_pixels` or `max_render_bytes`.
    fn extract_image<'py>(
        &self,
        py: Python<'py>,
        page_index: usize,
        index: usize,
    ) -> PyResult<Bound<'py, PyDict>> {
        let inner = &self.inner;
        let image = run(py, || {
            Ok(pdf::text::extract_image(inner, page_index, index)?)
        })?;
        let dict = PyDict::new(py);
        dict.set_item("ext", image_ext(image.format))?;
        dict.set_item("image", PyBytes::new(py, &image.data))?;
        dict.set_item("width", image.width)?;
        dict.set_item("height", image.height)?;
        Ok(dict)
    }

    /// Words in page content order, with their boxes and zero-based block, line and word indices.
    /// Coordinates are in unrotated PDF user space, y up. Character boxes outside the page crop
    /// or the bounds of a graphics clip are omitted. Set `annotations` to read appearances too.
    #[pyo3(signature = (page_index, annotations = false))]
    fn words<'py>(
        &self,
        py: Python<'py>,
        page_index: usize,
        annotations: bool,
    ) -> PyResult<Vec<Bound<'py, PyDict>>> {
        let words = run(py, || {
            Ok(pdf::text::words(&self.inner, page_index, annotations)?)
        })?;
        word_dicts(py, words)
    }

    /// Text grouped into blocks, each with its box and lines. Each line has a box, a writing
    /// direction and its words, in the same order and coordinates as `words`.
    #[pyo3(signature = (page_index, annotations = false))]
    fn text_blocks<'py>(
        &self,
        py: Python<'py>,
        page_index: usize,
        annotations: bool,
    ) -> PyResult<Vec<Bound<'py, PyDict>>> {
        let blocks = run(py, || {
            Ok(pdf::text::text_blocks(
                &self.inner,
                page_index,
                annotations,
            )?)
        })?;
        blocks
            .into_iter()
            .map(|block| {
                let lines = PyList::empty(py);
                for line in block.lines {
                    lines.append(line_dict(py, line)?)?;
                }
                let item = PyDict::new(py);
                item.set_item("bbox", text_box(block.bbox))?;
                item.set_item("lines", lines)?;
                Ok(item)
            })
            .collect()
    }

    /// The lines of the page as a reader sees them, in content order: the lines of `text_blocks`,
    /// each joined to the one just before it in the content when it continues it, starting after
    /// its end and at its height. The cells of a table row written one after the other, a value
    /// aligned to the right of its label and the words of a justified line set far apart are one
    /// line each. Only a line and the next one in the content are joined: two columns of prose
    /// stay apart, the first one first, as long as the second starts higher than the first
    /// ends; content written row by row comes out row by row, and the cells of a table written
    /// column by column stay apart. With `annotations`, the text of an annotation continues the
    /// page's like any other. A line written near a diagonal is never joined. Each line
    /// is as a line of `text_blocks` (`direction`, `bbox`, `words`), and each word keeps the
    /// indices it has there.
    #[pyo3(signature = (page_index, annotations = false))]
    fn text_lines<'py>(
        &self,
        py: Python<'py>,
        page_index: usize,
        annotations: bool,
    ) -> PyResult<Vec<Bound<'py, PyDict>>> {
        let lines = run(py, || {
            Ok(pdf::text::text_lines(&self.inner, page_index, annotations)?)
        })?;
        lines.into_iter().map(|line| line_dict(py, line)).collect()
    }

    /// Case-insensitive substring search. Each occurrence has a quadrilateral for each line it
    /// covers. Corners are top-left, top-right, bottom-left, bottom-right in the writing direction.
    #[pyo3(signature = (page_index, needle, annotations = false))]
    fn search(
        &self,
        py: Python<'_>,
        page_index: usize,
        needle: &str,
        annotations: bool,
    ) -> PyResult<Vec<Vec<SearchQuad>>> {
        let hits = run(py, || {
            Ok(pdf::text::search(
                &self.inner,
                page_index,
                needle,
                annotations,
            )?)
        })?;
        Ok(hits
            .into_iter()
            .map(|hit| {
                hit.into_iter()
                    .map(|quad| {
                        let [tl, tr, bl, br] = quad.map(|[x, y]| (x, y));
                        (tl, tr, bl, br)
                    })
                    .collect()
            })
            .collect())
    }

    /// The glyphs page `page_index` (from 0) draws, in the order of its content (forms and
    /// Type 3 glyphs included), then with `annotations` those its annotations' appearances draw
    /// (as MuPDF's text includes them), each a dict in the page's default user space
    /// (unrotated, y up; read the crop box from `geometry`): `text` (None when the font does not
    /// say), `origin` and `end` (where its advance ends: the gap to the next glyph's origin is
    /// the space a word space or a `TJ` adjustment leaves), `bbox` (from the font's descent to
    /// its ascent, at least an em tall, as PyMuPDF gives it), `ink` (its outline's box, or None),
    /// `size` (as PyMuPDF gives it: the side of a square as large as an em square after the text
    /// and current transformation matrices, so less than the font size for an em stretched or
    /// squeezed), `direction` (unit vector of the baseline), `font` (`/BaseFont`
    /// as written, or None), `invisible` (the text layer of a scan, usually), `overdrawn` (repeats
    /// the glyph shown before it, less than a tenth of an em away: bold faked by drawing twice,
    /// leaders drawn over one another; leave those out to read the page's text), `actual_text`
    /// (what the document says the glyph reads as instead, through an `/ActualText` in a
    /// marked-content sequence or on the structure element: the whole text on the first glyph it
    /// covers, "" on the others; None when nothing says). A page's text, as a reader reads it:
    /// `actual_text` when not None, else `text` unless `overdrawn`. `annotation` tells the
    /// glyphs an annotation's appearance draws.
    #[pyo3(signature = (page_index, annotations = false))]
    fn glyphs<'py>(
        &self,
        py: Python<'py>,
        page_index: usize,
        annotations: bool,
    ) -> PyResult<Vec<Bound<'py, PyDict>>> {
        let inner = &self.inner;
        let found = run(py, || {
            Ok(pdf::text::glyphs(inner, page_index, annotations)?)
        })?;
        // Keys interned, and each font's name made once: a page has thousands of glyphs.
        let mut fonts: HashMap<String, Bound<'py, PyString>> = HashMap::new();
        found
            .into_iter()
            .map(|glyph| {
                let dict = PyDict::new(py);
                dict.set_item(intern!(py, "text"), glyph.text)?;
                dict.set_item(intern!(py, "origin"), (glyph.origin[0], glyph.origin[1]))?;
                dict.set_item(intern!(py, "end"), (glyph.end[0], glyph.end[1]))?;
                let [x1, y1, x2, y2] = glyph.bbox;
                dict.set_item(intern!(py, "bbox"), (x1, y1, x2, y2))?;
                dict.set_item(
                    intern!(py, "ink"),
                    glyph.ink.map(|[a, b, c, d]| (a, b, c, d)),
                )?;
                dict.set_item(intern!(py, "size"), glyph.size)?;
                dict.set_item(
                    intern!(py, "direction"),
                    (glyph.direction[0], glyph.direction[1]),
                )?;
                let font = glyph.font.map(|name| {
                    fonts
                        .entry(name)
                        .or_insert_with_key(|name| PyString::new(py, name))
                        .clone()
                });
                dict.set_item(intern!(py, "font"), font)?;
                dict.set_item(intern!(py, "invisible"), glyph.invisible)?;
                dict.set_item(intern!(py, "overdrawn"), glyph.overdrawn)?;
                dict.set_item(intern!(py, "actual_text"), glyph.actual_text)?;
                dict.set_item(intern!(py, "annotation"), glyph.annotation)?;
                Ok(dict)
            })
            .collect()
    }
}
