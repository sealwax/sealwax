//! Redaction: content taken out of pages for good.

use js_sys::{Array, Object, Uint8Array};
use sealwax_core::{Document as CoreDocument, OpenOptions};
use wasm_bindgen::prelude::*;

use crate::document::Document;
use crate::errors::{annots_error, argument, core_error};
use crate::limits::limits;
use crate::pages::compact;
use crate::values::{count, get, set};

/// Whether the PDF in `data` holds a redaction mark (a `/Redact` annotation). A PDF that cannot
/// be read counts as marked: a copy of it must not skip what redacting asks for.
#[wasm_bindgen(js_name = hasRedactionMarks)]
#[must_use]
pub fn has_redaction_marks(
    data: &[u8],
    #[wasm_bindgen(unchecked_optional_param_type = "{ limits?: Limits }")] options: Option<JsValue>,
) -> bool {
    let Ok(limits) = limits(options.as_ref().and_then(|o| get(o, "limits"))) else {
        return true;
    };
    CoreDocument::open(data.to_vec(), &OpenOptions::default().limits(limits))
        .and_then(|doc| doc.has_redaction_marks())
        .unwrap_or(true)
}

fn redact_options(options: Option<&JsValue>) -> Result<sealwax_text::RedactOptions, JsValue> {
    let text = |key: &str| {
        options
            .and_then(|o| get(o, key))
            .and_then(|v| v.as_string())
    };
    let images = match text("images").as_deref() {
        None | Some("pixels") => sealwax_text::ImageRedaction::Pixels,
        Some("remove") => sealwax_text::ImageRedaction::Remove,
        Some("keep") => sealwax_text::ImageRedaction::Keep,
        Some(_) => {
            return Err(argument(
                "images must be \"pixels\", \"remove\" or \"keep\"",
            ));
        }
    };
    let paths = match text("paths").as_deref() {
        None | Some("touched") => sealwax_text::PathRedaction::Touched,
        Some("covered") => sealwax_text::PathRedaction::Covered,
        Some("keep") => sealwax_text::PathRedaction::Keep,
        Some(_) => {
            return Err(argument(
                "paths must be \"touched\", \"covered\" or \"keep\"",
            ));
        }
    };
    Ok(sealwax_text::RedactOptions::default()
        .images(images)
        .paths(paths))
}

fn redacted_object(done: &sealwax_text::Redacted) -> Object {
    let object = Object::new();
    set(&object, "glyphs", count(done.glyphs));
    set(&object, "operators", count(done.operators));
    set(&object, "forms", count(done.forms));
    set(&object, "stringsUnread", count(done.strings_unread));
    set(&object, "images", count(done.images));
    set(&object, "imagesRemoved", count(done.images_removed));
    set(&object, "paths", count(done.paths));
    set(&object, "replacementTexts", count(done.replacement_texts));
    object
}

#[wasm_bindgen]
impl Document {
    /// Take out of page `pageIndex` (from 0) what it draws under `areas` (boxes in its default
    /// user space, unrotated, y up): the glyphs (a glyph an area overlaps goes whole, nothing
    /// after it moves), the images' pixels (`images`: "pixels", "remove" or "keep"), the paths
    /// painted there (`paths`: "touched", "covered" or "keep"), and the `/ActualText`, `/Alt`
    /// and `/E` standing for what lost content. Annotations stay: flatten first. The document
    /// then refuses `saveIncremental()`. Follow with `rebuiltForRedaction()`: what the pages no
    /// longer reach stays in this document.
    ///
    /// # Errors
    /// A `PdfError`, or a `RangeError` for a bad area or option.
    #[wasm_bindgen(js_name = redact, unchecked_return_type = "Redacted")]
    pub fn redact(
        &mut self,
        page_index: usize,
        #[wasm_bindgen(unchecked_param_type = "Box[]")] areas: Array,
        #[wasm_bindgen(unchecked_optional_param_type = "RedactOptions")] options: Option<JsValue>,
    ) -> Result<Object, JsValue> {
        let mut rects = Vec::new();
        for area in areas.iter() {
            let numbers: Option<Vec<f64>> = Array::is_array(&area)
                .then(|| Array::from(&area).iter().map(|v| v.as_f64()).collect())
                .flatten();
            let [x1, y1, x2, y2] = numbers
                .and_then(|n| <[f64; 4]>::try_from(n).ok())
                .ok_or_else(|| argument("each area must be [x1, y1, x2, y2]"))?;
            rects.push(sealwax_core::Rect::from_corners(x1, y1, x2, y2));
        }
        let options = redact_options(options.as_ref())?;
        let done = sealwax_text::redact(&mut self.inner, page_index, &rects, &options)
            .map_err(|error| core_error(&error))?;
        Ok(redacted_object(&done))
    }

    /// Apply every redaction mark (`/Redact`): the other annotations flattened first (links
    /// stay), what the pages draw under the marks taken out as `redact` does, each mark's area
    /// painted with its interior colour and its overlay text written, the marks and the links
    /// under them taken out. Follow with `rebuiltForRedaction()`.
    ///
    /// # Errors
    /// A `PdfError`, or a `RangeError` for a bad option.
    #[wasm_bindgen(js_name = applyRedactions, unchecked_return_type = "AppliedRedactions")]
    pub fn apply_redactions(
        &mut self,
        #[wasm_bindgen(unchecked_optional_param_type = "RedactOptions")] options: Option<JsValue>,
    ) -> Result<Object, JsValue> {
        let options = redact_options(options.as_ref())?;
        let applied = sealwax_annots::apply_redactions(&mut self.inner, &options)
            .map_err(|error| annots_error(&error))?;
        let object = Object::new();
        set(&object, "marks", count(applied.marks));
        set(&object, "pages", count(applied.pages));
        set(&object, "linksRemoved", count(applied.links_removed));
        set(&object, "redacted", redacted_object(&applied.redacted));
        Ok(object)
    }

    /// Whether a page holds a redaction mark (a `/Redact` annotation).
    ///
    /// # Errors
    /// A `PdfError`.
    #[wasm_bindgen(js_name = hasRedactionMarks)]
    pub fn has_redaction_marks(&self) -> Result<bool, JsValue> {
        self.inner
            .has_redaction_marks()
            .map_err(|error| core_error(&error))
    }

    /// A new PDF, saved compressed, of this document's pages alone, for a copy whose redactions
    /// another engine applied: each page keeps only `/Type`, its boxes, `/Rotate`, `/UserUnit`,
    /// `/Resources`, `/Contents`, `/Annots` and `/Group`; the widgets and hidden annotations are
    /// taken out; the optional content is kept, so that a layer turned off stays off; the form,
    /// the document information, the XMP metadata, the outline and the embedded files stay
    /// behind, as do the forms, images and tiling patterns no page draws, the other resources no
    /// content names, the private data, the metadata and the attached files of what is drawn, and
    /// the files and sounds of the annotations left.
    ///
    /// # Errors
    /// A `PdfError`: also when a content cannot be decoded and its resources name what no other
    /// draws, which may be what was redacted.
    #[wasm_bindgen(js_name = rebuiltForRedaction)]
    pub fn rebuilt_for_redaction(&self) -> Result<Uint8Array, JsValue> {
        let rebuilt = self
            .inner
            .rebuilt_for_redaction()
            .map_err(|error| core_error(&error))?;
        compact(&rebuilt, self.inner.limits())
    }
}
