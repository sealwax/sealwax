//! Pictures: placed on a page, added as pages, or made into a document.

use js_sys::{Array, Object, Uint8Array};
use sealwax_core::{Rect, SaveOptions};
use wasm_bindgen::prelude::*;

use crate::document::Document;
use crate::errors::{annots_error, argument, core_error};
use crate::limits::limits;
use crate::values::{bytes, count, get, set};

/// A new PDF of a page for each photo of `photos` (JPEG or PNG), as `addPhotoPages` adds
/// them: `{ pdf, unreadable }`.
///
/// # Errors
/// A `RangeError` when no photo can be read.
#[wasm_bindgen(js_name = photosToPdf, unchecked_return_type = "{ pdf: Uint8Array; unreadable: number[] }")]
pub fn photos_to_pdf(
    #[wasm_bindgen(unchecked_param_type = "Uint8Array[]")] photos: Array,
    #[wasm_bindgen(unchecked_optional_param_type = "{ limits?: Limits }")] options: Option<JsValue>,
) -> Result<Object, JsValue> {
    let limits = limits(options.as_ref().and_then(|o| get(o, "limits")))?;
    let photos = photo_bytes(&photos)?;
    let borrowed: Vec<&[u8]> = photos.iter().map(Vec::as_slice).collect();
    let (doc, report) =
        sealwax_annots::photos_document(&borrowed, limits).map_err(|error| annots_error(&error))?;
    let saved = doc
        .save(&SaveOptions::default())
        .map_err(|error| core_error(&error))?;
    let object = photo_report(report.added, &report.unreadable);
    set(&object, "pdf", bytes(&saved));
    Ok(object)
}

fn photo_bytes(photos: &Array) -> Result<Vec<Vec<u8>>, JsValue> {
    photos
        .iter()
        .map(|photo| {
            if photo.is_instance_of::<Uint8Array>() {
                Ok(Uint8Array::from(photo).to_vec())
            } else {
                Err(argument("each photo must be a Uint8Array"))
            }
        })
        .collect()
}

fn photo_report(added: usize, unreadable: &[usize]) -> Object {
    let object = Object::new();
    set(&object, "added", count(added));
    let list: Array = unreadable.iter().map(|index| count(*index)).collect();
    set(&object, "unreadable", list);
    object
}

#[wasm_bindgen]
impl Document {
    /// Draw JPEG or PNG bytes in [left, bottom, right, top] in default PDF user space.
    /// Fits and centers the image. Pass false as the fourth argument to stretch it.
    ///
    /// # Errors
    /// A `RangeError` for invalid arguments or a `PdfLimitError` past the pixel budget.
    #[wasm_bindgen(js_name = insertImage)]
    pub fn insert_image(
        &mut self,
        page_index: usize,
        #[wasm_bindgen(unchecked_param_type = "Box")] rect: Array,
        data: &[u8],
        keep_proportion: Option<bool>,
    ) -> Result<(), JsValue> {
        if !Array::is_array(&rect) || rect.length() != 4 {
            return Err(argument("rect must be [left, bottom, right, top]"));
        }
        let coord = |i| {
            rect.get(i)
                .as_f64()
                .ok_or_else(|| argument("rect coordinates must be numbers"))
        };
        let rect = Rect {
            x1: coord(0)?,
            y1: coord(1)?,
            x2: coord(2)?,
            y2: coord(3)?,
        };
        sealwax_annots::insert_image(
            &mut self.inner,
            page_index,
            rect,
            data,
            keep_proportion.unwrap_or(true),
        )
        .map_err(|error| annots_error(&error))
    }

    /// Add a page for each photo of `photos` (JPEG or PNG), in order, after the document's
    /// pages: a US Letter sheet, portrait or landscape as the photo shows, half an inch of
    /// margin, the photo centered and fitted without being stretched; a JPEG embedded as it is,
    /// the orientation of its EXIF data made the page's rotation. Returns `added` and
    /// `unreadable` (the photos, from 0, that could not be read).
    ///
    /// # Errors
    /// A `PdfError`.
    #[wasm_bindgen(js_name = addPhotoPages, unchecked_return_type = "PhotoPages")]
    pub fn add_photo_pages(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "Uint8Array[]")] photos: Array,
    ) -> Result<Object, JsValue> {
        let photos = photo_bytes(&photos)?;
        let borrowed: Vec<&[u8]> = photos.iter().map(Vec::as_slice).collect();
        let report = sealwax_annots::add_photo_pages(&mut self.inner, &borrowed)
            .map_err(|error| annots_error(&error))?;
        Ok(photo_report(report.added, &report.unreadable))
    }
}
