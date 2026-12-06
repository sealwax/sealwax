//! Flattening: fields and annotations drawn into their pages, the template a form leaves once
//! what was filled is taken away, and what annotations taken out of pages leave in the structure
//! tree.

use std::collections::BTreeMap;

use js_sys::{Object, Uint8Array};
use sealwax_annots::{Flattened, TemplateOptions, flatten, flatten_fields};
use sealwax_core::{Document as CoreDocument, OpenOptions, SaveOptions};
use wasm_bindgen::prelude::*;

use crate::document::Document;
use crate::errors::{annots_error, argument, core_error};
use crate::limits::limits;
use crate::values::{bytes, count, get, set};

pub(crate) fn flattened(report: &Flattened) -> Object {
    let object = Object::new();
    set(&object, "painted", count(report.painted));
    set(&object, "drawn", count(report.drawn));
    set(&object, "linksKept", count(report.links_kept));
    set(&object, "dropped", counts(&report.dropped));
    set(
        &object,
        "charactersReplaced",
        count(report.characters_replaced),
    );
    object
}

fn counts(map: &BTreeMap<String, usize>) -> Object {
    let object = Object::new();
    for (key, value) in map {
        set(&object, key, count(*value));
    }
    object
}

/// The PDF in `data` with every annotation but links flattened into its page, the form taken out
/// with the signature permissions (`/Perms`) and validation data (`/DSS`).
///
/// # Errors
/// A `PdfError`.
#[wasm_bindgen(js_name = flattenBytes)]
pub fn flatten_bytes(
    data: &[u8],
    #[wasm_bindgen(unchecked_optional_param_type = "{ limits?: Limits }")] options: Option<JsValue>,
) -> Result<Uint8Array, JsValue> {
    let options =
        OpenOptions::default().limits(limits(options.as_ref().and_then(|o| get(o, "limits")))?);
    let mut document =
        CoreDocument::open(data.to_vec(), &options).map_err(|error| core_error(&error))?;
    flatten(&mut document).map_err(|error| annots_error(&error))?;
    document
        .save(&SaveOptions::default())
        .map(|saved| bytes(&saved))
        .map_err(|error| core_error(&error))
}

#[wasm_bindgen]
impl Document {
    /// Make the document a template: every field cleared with its empty appearance drawn, the
    /// XFA form taken out, the annotations a person added over the pages taken out (markup and
    /// their pop-ups; links and widgets stay) unless `keepAnnotations`, the information's title
    /// set to `title`, its author, subject and keywords and the XMP metadata taken out. What was
    /// replaced is left out of a full `save()`. Signatures go as with `removeSignatures`, the
    /// certification's lock and validation data with them, and `saveIncremental()` is then
    /// refused. What the pages' content draws stays.
    ///
    /// # Errors
    /// A `PdfError`, or a `RangeError` without a title.
    #[wasm_bindgen(
        js_name = clearTemplate,
        unchecked_return_type = "{ fields: number; annotationsRemoved: number }"
    )]
    pub fn clear_template(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "{ title: string; keepAnnotations?: boolean }")]
        options: JsValue,
    ) -> Result<Object, JsValue> {
        let title = get(&options, "title")
            .and_then(|v| v.as_string())
            .ok_or_else(|| argument("title must be a string"))?;
        let keep = get(&options, "keepAnnotations").is_some_and(|v| v.is_truthy());
        let options = TemplateOptions::new(&title).keep_annotations(keep);
        let cleared = sealwax_annots::clear_template(&mut self.inner, &options)
            .map_err(|error| annots_error(&error))?;
        let object = Object::new();
        set(&object, "fields", count(cleared.fields));
        set(
            &object,
            "annotationsRemoved",
            count(cleared.annotations_removed),
        );
        Ok(object)
    }

    /// What `clearTemplate` would clear or take out.
    ///
    /// # Errors
    /// A `PdfError`.
    #[wasm_bindgen(js_name = templateContent, unchecked_return_type = "TemplateContent")]
    pub fn template_content(&self) -> Result<Object, JsValue> {
        let content =
            sealwax_annots::template_content(&self.inner).map_err(|error| annots_error(&error))?;
        let object = Object::new();
        set(&object, "pages", count(content.pages));
        set(&object, "fields", count(content.fields));
        set(&object, "annotations", count(content.annotations));
        Ok(object)
    }

    /// Flatten every annotation but links into its page and take the form out; with
    /// `fieldsOnly`, the form's widgets alone, every other annotation kept as it is. The
    /// signature permissions (`/Perms`) and validation data (`/DSS`) go with the form; when that
    /// takes signature data out, `saveIncremental()` is refused from then on.
    ///
    /// # Errors
    /// A `PdfError`.
    #[wasm_bindgen(unchecked_return_type = "Flattened")]
    pub fn flatten(
        &mut self,
        #[wasm_bindgen(unchecked_optional_param_type = "{ fieldsOnly?: boolean }")] options: Option<
            JsValue,
        >,
    ) -> Result<Object, JsValue> {
        let fields_only = options
            .as_ref()
            .and_then(|o| get(o, "fieldsOnly"))
            .is_some_and(|v| v.is_truthy());
        let report = if fields_only {
            flatten_fields(&mut self.inner)
        } else {
            flatten(&mut self.inner)
        }
        .map_err(|error| annots_error(&error))?;
        Ok(flattened(&report))
    }

    /// After another engine flattened the form: take out the widgets it left because they are
    /// hidden (`Hidden` or `NoView`), then the form itself, which still holds the values, with
    /// the signature permissions (`/Perms`) and validation data (`/DSS`): when that takes
    /// signature data out, `saveIncremental()` is refused from then on. Returns the widgets taken
    /// out.
    ///
    /// # Errors
    /// A `PdfError` when a page still holds a visible widget (the flattening did not happen):
    /// nothing is changed then.
    #[wasm_bindgen(js_name = clearFlattenedForm)]
    pub fn clear_flattened_form(&mut self) -> Result<usize, JsValue> {
        self.inner
            .clear_flattened_form()
            .map_err(|error| core_error(&error))
    }

    /// Take out of a tagged document's structure tree what ties it to annotations no page lists
    /// any more, after they were taken out by other means than sealwax's: the references to
    /// them, the elements that leaves without kids, and their entries in the parent tree. A full
    /// save then leaves the annotations out, and what they hold. sealwax's own operations
    /// (flattening, redaction, `clearTemplate`, `removeSignatures`, `clearFlattenedForm`)
    /// already do it. Returns how many references were taken out.
    ///
    /// # Errors
    /// A `PdfError`: a `PdfLimitError` for a structure tree past what sealwax walks (rather than
    /// references left behind), a `PdfTimeoutError` past the document's deadline.
    #[wasm_bindgen(js_name = untieRemovedAnnotations)]
    pub fn untie_removed_annotations(&mut self) -> Result<usize, JsValue> {
        self.inner
            .untie_removed_annotations()
            .map_err(|error| core_error(&error))
    }
}
