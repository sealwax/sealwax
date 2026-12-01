//! What a document says about itself and how it is navigated: metadata, outline and links.

use js_sys::{Array, Object};
use wasm_bindgen::prelude::*;

use crate::document::Document;
use crate::errors::core_error;
use crate::values::{count, rect, set};

/// What an encryption allows, as `metadata()` gives it: None when it gives no permissions.
fn permissions(encryption: &sealwax_core::Encryption) -> Option<JsValue> {
    let allowed = Object::new();
    set(&allowed, "flags", encryption.permissions?);
    #[allow(clippy::cast_precision_loss)]
    set(&allowed, "revision", encryption.revision as f64);
    set(&allowed, "fillForms", encryption.allows_filling_forms()?);
    Some(JsValue::from(allowed))
}

#[wasm_bindgen]
impl Document {
    /// What the document says about itself, never failing.
    #[wasm_bindgen(unchecked_return_type = "Metadata")]
    #[must_use]
    pub fn metadata(&self) -> Object {
        let metadata = self.inner.metadata();
        let object = Object::new();
        set(&object, "version", metadata.version.as_str());
        set(&object, "encrypted", metadata.encrypted);
        set(
            &object,
            "encryption",
            metadata
                .encryption
                .as_ref()
                .map_or(JsValue::NULL, |e| JsValue::from(e.description())),
        );
        let allowed = metadata.encryption.as_ref().and_then(permissions);
        set(&object, "permissions", allowed.unwrap_or(JsValue::NULL));
        set(&object, "linearized", metadata.linearized);
        set(&object, "hasForms", metadata.has_forms);
        set(&object, "hasSignatures", metadata.has_signatures);
        let signed = count(metadata.signed_signature_fields);
        set(&object, "signedSignatureFields", signed);
        set(
            &object,
            "pdfa",
            metadata.pdfa.map_or(JsValue::NULL, JsValue::from),
        );
        let info = Object::new();
        for (key, value) in &metadata.info {
            set(&info, key, value.as_str());
        }
        set(&object, "info", info);
        object
    }

    /// The outline, flat and depth first; named destinations resolved, never a guess.
    ///
    /// # Errors
    /// A `PdfError`.
    #[wasm_bindgen(unchecked_return_type = "OutlineEntry[]")]
    pub fn outline(&self) -> Result<Array, JsValue> {
        let entries = self.inner.outline().map_err(|error| core_error(&error))?;
        Ok(entries
            .into_iter()
            .map(|entry| {
                let object = Object::new();
                set(&object, "level", count(entry.level));
                set(&object, "title", entry.title);
                set(
                    &object,
                    "pageNumber",
                    entry
                        .page_index
                        .map_or(JsValue::NULL, |index| count(index + 1)),
                );
                JsValue::from(object)
            })
            .collect())
    }

    /// The links of page `pageIndex` (from 0), in the order of its annotations: each its
    /// rectangle and where it leads (`kind`: "page", "uri", "file", "named" or "unknown"; page
    /// numbers from 1). Never a guess.
    ///
    /// # Errors
    /// A `RangeError` for a page the document does not have; a `PdfError`.
    #[wasm_bindgen(unchecked_return_type = "Link[]")]
    pub fn links(&self, page_index: usize) -> Result<Array, JsValue> {
        let links = self
            .inner
            .links(page_index)
            .map_err(|error| core_error(&error))?;
        Ok(links
            .into_iter()
            .map(|link| {
                let object = Object::new();
                set(&object, "rect", rect(link.rect));
                let page = |index: Option<usize>| index.map_or(JsValue::NULL, |i| count(i + 1));
                match link.target {
                    sealwax_core::LinkTarget::Page(index) => {
                        set(&object, "kind", "page");
                        set(&object, "pageNumber", count(index + 1));
                    }
                    sealwax_core::LinkTarget::Uri(uri) => {
                        set(&object, "kind", "uri");
                        set(&object, "uri", uri);
                    }
                    sealwax_core::LinkTarget::File { name, page_index } => {
                        set(&object, "kind", "file");
                        set(&object, "file", name);
                        set(&object, "pageNumber", page(page_index));
                    }
                    sealwax_core::LinkTarget::Named(name) => {
                        set(&object, "kind", "named");
                        set(&object, "name", name);
                    }
                    sealwax_core::LinkTarget::Unknown { action } => {
                        set(&object, "kind", "unknown");
                        set(&object, "name", action.map_or(JsValue::NULL, JsValue::from));
                    }
                    _ => {
                        set(&object, "kind", "unknown");
                        set(&object, "name", JsValue::NULL);
                    }
                }
                JsValue::from(object)
            })
            .collect())
    }
}
