//! What pages hold, read: words, blocks of text, glyphs, searches, drawings and images.

use std::collections::HashMap;

use js_sys::{Array, Object, Reflect};
use wasm_bindgen::prelude::*;

use crate::document::Document;
use crate::errors::core_error;
use crate::values::{bytes, count, numbers, set};

fn word_objects(words: Vec<sealwax_text::Word>) -> Array {
    words
        .into_iter()
        .map(|word| {
            let item = Object::new();
            set(&item, "text", word.text);
            set(&item, "bbox", numbers(&word.bbox));
            set(&item, "block", count(word.block));
            set(&item, "line", count(word.line));
            set(&item, "word", count(word.word));
            item
        })
        .collect()
}

/// A line: its box, its writing direction and its words.
fn line_object(line: sealwax_text::TextLine) -> Object {
    let item = Object::new();
    set(&item, "bbox", numbers(&line.bbox));
    set(&item, "direction", numbers(&line.direction));
    set(&item, "words", word_objects(line.words));
    item
}

/// The keys of a glyph's object, as JavaScript strings.
struct GlyphKeys {
    text: JsValue,
    origin: JsValue,
    end: JsValue,
    bbox: JsValue,
    ink: JsValue,
    size: JsValue,
    direction: JsValue,
    font: JsValue,
    invisible: JsValue,
    overdrawn: JsValue,
    actual_text: JsValue,
    annotation: JsValue,
}

impl GlyphKeys {
    fn new() -> Self {
        Self {
            text: JsValue::from_str("text"),
            origin: JsValue::from_str("origin"),
            end: JsValue::from_str("end"),
            bbox: JsValue::from_str("bbox"),
            ink: JsValue::from_str("ink"),
            size: JsValue::from_str("size"),
            direction: JsValue::from_str("direction"),
            font: JsValue::from_str("font"),
            invisible: JsValue::from_str("invisible"),
            overdrawn: JsValue::from_str("overdrawn"),
            actual_text: JsValue::from_str("actualText"),
            annotation: JsValue::from_str("annotation"),
        }
    }
}

#[wasm_bindgen]
impl Document {
    /// The images page `pageIndex` (from 0) draws, in the order of its content, forms included
    /// (an image drawn twice is listed twice; annotations left out). As `images` in Python.
    ///
    /// # Errors
    /// A `RangeError` for a page the document does not have; a `PdfError`.
    #[wasm_bindgen(unchecked_return_type = "PageImage[]")]
    pub fn images(&self, page_index: usize) -> Result<Array, JsValue> {
        let found =
            sealwax_text::images(&self.inner, page_index).map_err(|error| core_error(&error))?;
        Ok(found
            .into_iter()
            .map(|image| {
                let object = Object::new();
                set(&object, "bbox", numbers(&image.bbox));
                set(&object, "transform", numbers(&image.transform));
                set(&object, "width", image.width);
                set(&object, "height", image.height);
                set(
                    &object,
                    "xref",
                    image
                        .object
                        .map_or(JsValue::NULL, |id| JsValue::from(id.number)),
                );
                set(
                    &object,
                    "colorSpace",
                    image.color_space.map_or(JsValue::NULL, JsValue::from),
                );
                set(
                    &object,
                    "bitsPerComponent",
                    image
                        .bits_per_component
                        .map_or(JsValue::NULL, JsValue::from),
                );
                let filters: Array = image.filters.into_iter().map(JsValue::from).collect();
                set(&object, "filters", filters);
                set(&object, "stencil", image.stencil);
                set(&object, "masked", image.masked);
                JsValue::from(object)
            })
            .collect())
    }

    /// The `index`-th image (from 0) of `images(pageIndex)`: as stored when it is a JPEG or
    /// JPEG 2000 without mask, decode array or other filter, else a PNG of its pixels. As
    /// `extract_image` in Python.
    ///
    /// # Errors
    /// A `RangeError` for a page or an image the page does not have; a `PdfError` (a
    /// `PdfLimitError` past `maxImagePixels` or `maxRenderBytes`).
    #[wasm_bindgen(js_name = extractImage, unchecked_return_type = "ExtractedImage")]
    pub fn extract_image(&self, page_index: usize, index: usize) -> Result<Object, JsValue> {
        let image = sealwax_text::extract_image(&self.inner, page_index, index)
            .map_err(|error| core_error(&error))?;
        let object = Object::new();
        let ext = match image.format {
            sealwax_text::ImageFormat::Jpeg => "jpeg",
            sealwax_text::ImageFormat::Jpeg2000 => "jpx",
            _ => "png",
        };
        set(&object, "ext", ext);
        set(&object, "image", bytes(&image.data));
        set(&object, "width", image.width);
        set(&object, "height", image.height);
        Ok(object)
    }

    /// What page `pageIndex` (from 0) paints with straight lines, each shape with how it is
    /// painted, in the order of its content (forms included); with `annotations`, then what its
    /// shown annotations' appearances paint. As `drawings` in Python.
    ///
    /// # Errors
    /// A `RangeError` for a page the document does not have; a `PdfError` (a `PdfLimitError`
    /// for a page past the limits, a `PdfTimeoutError`).
    #[wasm_bindgen(unchecked_return_type = "Drawings")]
    pub fn drawings(
        &self,
        page_index: usize,
        annotations: Option<bool>,
    ) -> Result<Object, JsValue> {
        let found = sealwax_text::drawings(&self.inner, page_index, annotations.unwrap_or(false))
            .map_err(|error| core_error(&error))?;
        let shape = |painted: sealwax_text::Painted| {
            let object = Object::new();
            set(&object, "filled", painted.filled());
            set(&object, "stroked", painted.stroked());
            object
        };
        let lines: Array = found
            .lines
            .iter()
            .zip(&found.lines_painted)
            .zip(&found.lines_subpath)
            .map(|(([x0, y0, x1, y1], painted), subpath)| {
                let object = shape(*painted);
                set(&object, "from", numbers(&[*x0, *y0]));
                set(&object, "to", numbers(&[*x1, *y1]));
                set(&object, "subpath", count(*subpath));
                JsValue::from(object)
            })
            .collect();
        let rectangles: Array = found
            .rectangles
            .iter()
            .zip(&found.rectangles_painted)
            .map(|(bounds, painted)| {
                let object = shape(*painted);
                set(&object, "box", numbers(bounds));
                JsValue::from(object)
            })
            .collect();
        let quads: Array = found
            .quads
            .iter()
            .zip(&found.quads_painted)
            .map(|(corners, painted)| {
                let object = shape(*painted);
                let corners: Array = corners
                    .iter()
                    .map(|corner| JsValue::from(numbers(corner)))
                    .collect();
                set(&object, "corners", corners);
                JsValue::from(object)
            })
            .collect();
        let object = Object::new();
        set(&object, "lines", lines);
        set(&object, "rectangles", rectangles);
        set(&object, "quads", quads);
        Ok(object)
    }

    /// Words in current page content order, including annotation appearances when requested.
    /// Character boxes outside the page crop or the bounds of a graphics clip are omitted.
    ///
    /// # Errors
    /// A page or limit error as for `glyphs`.
    #[wasm_bindgen(unchecked_return_type = "Word[]")]
    pub fn words(&self, page_index: usize, annotations: Option<bool>) -> Result<Array, JsValue> {
        let words = sealwax_text::words(&self.inner, page_index, annotations.unwrap_or(false))
            .map_err(|error| core_error(&error))?;
        Ok(word_objects(words))
    }

    /// Text blocks containing lines, their directions and their words.
    ///
    /// # Errors
    /// A page or limit error as for `glyphs`.
    #[wasm_bindgen(js_name = textBlocks, unchecked_return_type = "TextBlock[]")]
    pub fn text_blocks(
        &self,
        page_index: usize,
        annotations: Option<bool>,
    ) -> Result<Array, JsValue> {
        let blocks =
            sealwax_text::text_blocks(&self.inner, page_index, annotations.unwrap_or(false))
                .map_err(|error| core_error(&error))?;
        Ok(blocks
            .into_iter()
            .map(|block| {
                let lines: Array = block.lines.into_iter().map(line_object).collect();
                let item = Object::new();
                set(&item, "bbox", numbers(&block.bbox));
                set(&item, "lines", lines);
                item
            })
            .collect())
    }

    /// The lines of the page as a reader sees them, in content order: the lines of `textBlocks`,
    /// each joined to the one just before it in the content when it continues it, starting after
    /// its end and at its height. The cells of a table row written one after the other, a value
    /// aligned to the right of its label and the words of a justified line set far apart are one
    /// line each. Only a line and the next one in the content are joined: two columns of prose
    /// stay apart, the first one first, as long as the second starts higher than the first
    /// ends; content written row by row comes out row by row, and the cells of a table written
    /// column by column stay apart. With `annotations`, the text of an annotation continues the
    /// page's like any other. A line written near a diagonal is never joined. Each word
    /// keeps the indices it has in `textBlocks`.
    ///
    /// # Errors
    /// A page or limit error as for `glyphs`.
    #[wasm_bindgen(js_name = textLines, unchecked_return_type = "TextLine[]")]
    pub fn text_lines(
        &self,
        page_index: usize,
        annotations: Option<bool>,
    ) -> Result<Array, JsValue> {
        let lines = sealwax_text::text_lines(&self.inner, page_index, annotations.unwrap_or(false))
            .map_err(|error| core_error(&error))?;
        Ok(lines.into_iter().map(line_object).collect())
    }

    /// Case-insensitive substring search. Each occurrence contains its line quadrilaterals.
    ///
    /// # Errors
    /// A page or limit error as for `glyphs`.
    #[wasm_bindgen(unchecked_return_type = "TextQuad[][]")]
    pub fn search(
        &self,
        page_index: usize,
        needle: &str,
        annotations: Option<bool>,
    ) -> Result<Array, JsValue> {
        let hits = sealwax_text::search(
            &self.inner,
            page_index,
            needle,
            annotations.unwrap_or(false),
        )
        .map_err(|error| core_error(&error))?;
        Ok(hits
            .into_iter()
            .map(|hit| {
                hit.into_iter()
                    .map(|quad| quad.iter().map(|point| numbers(point)).collect::<Array>())
                    .collect::<Array>()
            })
            .collect())
    }

    /// The glyphs page `pageIndex` (from 0) draws, in the order of its content (forms and Type 3
    /// glyphs included); with `annotations`, then those its shown annotations' appearances draw.
    /// As `glyphs` in Python.
    ///
    /// # Errors
    /// A `RangeError` for a page the document does not have; a `PdfError` (a `PdfLimitError`
    /// for a page past the limits, a `PdfTimeoutError`).
    #[wasm_bindgen(unchecked_return_type = "Glyph[]")]
    pub fn glyphs(&self, page_index: usize, annotations: Option<bool>) -> Result<Array, JsValue> {
        let found = sealwax_text::glyphs(&self.inner, page_index, annotations.unwrap_or(false))
            .map_err(|error| core_error(&error))?;
        // A page has thousands of glyphs: each key made once, and each font's name.
        let keys = GlyphKeys::new();
        let mut fonts: HashMap<String, JsValue> = HashMap::new();
        let text = |value: Option<String>| value.map_or(JsValue::NULL, JsValue::from);
        Ok(found
            .into_iter()
            .map(|glyph| {
                let object = Object::new();
                let put = |key: &JsValue, value: JsValue| {
                    let _ = Reflect::set(&object, key, &value);
                };
                put(&keys.text, text(glyph.text));
                put(&keys.origin, numbers(&glyph.origin).into());
                put(&keys.end, numbers(&glyph.end).into());
                put(&keys.bbox, numbers(&glyph.bbox).into());
                put(
                    &keys.ink,
                    glyph.ink.map_or(JsValue::NULL, |ink| numbers(&ink).into()),
                );
                put(&keys.size, JsValue::from_f64(glyph.size));
                put(&keys.direction, numbers(&glyph.direction).into());
                let font = glyph.font.map_or(JsValue::NULL, |name| {
                    fonts
                        .entry(name)
                        .or_insert_with_key(|name| JsValue::from_str(name))
                        .clone()
                });
                put(&keys.font, font);
                put(&keys.invisible, JsValue::from_bool(glyph.invisible));
                put(&keys.overdrawn, JsValue::from_bool(glyph.overdrawn));
                put(&keys.actual_text, text(glyph.actual_text));
                put(&keys.annotation, JsValue::from_bool(glyph.annotation));
                JsValue::from(object)
            })
            .collect())
    }
}
