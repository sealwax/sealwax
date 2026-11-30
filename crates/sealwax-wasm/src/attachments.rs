//! Files attached to a document.

use js_sys::{Array, Object, Uint8Array};
use wasm_bindgen::prelude::*;

use crate::document::Document;
use crate::errors::core_error;
use crate::values::{bytes, count, get, rect, set};

#[wasm_bindgen]
impl Document {
    /// The files the document embeds: those of its `/EmbeddedFiles` in the order of their keys,
    /// then those its pages' file attachment annotations embed. As `attachments` in Python.
    ///
    /// # Errors
    /// A `PdfError`.
    #[wasm_bindgen(unchecked_return_type = "Attachment[]")]
    pub fn attachments(&self) -> Result<Array, JsValue> {
        let files = self
            .inner
            .attachments()
            .map_err(|error| core_error(&error))?;
        let text = |value: Option<String>| value.map_or(JsValue::NULL, JsValue::from);
        Ok(files
            .into_iter()
            .map(|file| {
                let object = Object::new();
                set(&object, "name", file.name);
                set(&object, "key", text(file.key));
                set(&object, "description", text(file.description));
                set(&object, "mimeType", text(file.mime_type));
                #[allow(clippy::cast_precision_loss)]
                let size = file
                    .size
                    .map_or(JsValue::NULL, |size| JsValue::from_f64(size as f64));
                set(&object, "size", size);
                set(&object, "created", text(file.created));
                set(&object, "modified", text(file.modified));
                set(&object, "relationship", text(file.relationship));
                set(
                    &object,
                    "pageNumber",
                    file.page_index.map_or(JsValue::NULL, |i| count(i + 1)),
                );
                set(
                    &object,
                    "rect",
                    file.rect.map_or(JsValue::NULL, |r| JsValue::from(rect(r))),
                );
                JsValue::from(object)
            })
            .collect())
    }

    /// The bytes of the `index`-th file (from 0) of `attachments()`, decoded.
    ///
    /// # Errors
    /// A `RangeError` for a file the document does not embed; a `PdfError` (a `PdfLimitError`
    /// past `maxStreamBytes`).
    #[wasm_bindgen(js_name = attachmentData)]
    pub fn attachment_data(&self, index: usize) -> Result<Uint8Array, JsValue> {
        self.inner
            .attachment_data(index)
            .map(|data| bytes(&data))
            .map_err(|error| core_error(&error))
    }

    /// Embed the file `data` named `name` (also its key in `/EmbeddedFiles`): compressed, its
    /// size and MD5 checksum given, associated with the document (`/AF`). As `add_attachment`
    /// in Python.
    ///
    /// # Errors
    /// A `RangeError` for a name empty or taken, a MIME type or a relationship it cannot take; a
    /// `PdfError` for a document claiming PDF/A-1 or PDF/A-2, or whose `/EmbeddedFiles` cannot be
    /// read whole (rewritten, it would lose the rest).
    #[wasm_bindgen(js_name = addAttachment)]
    pub fn add_attachment(
        &mut self,
        name: String,
        data: &[u8],
        #[wasm_bindgen(unchecked_param_type = "NewAttachment | undefined")] options: JsValue,
    ) -> Result<(), JsValue> {
        let mut file = sealwax_core::NewAttachment::new(name, data.to_vec());
        let text = |key: &str| get(&options, key).and_then(|value| value.as_string());
        file.description = text("description");
        file.mime_type = text("mimeType");
        file.relationship = text("relationship");
        file.modified = text("modified");
        self.inner
            .add_attachment(&file)
            .map_err(|error| core_error(&error))
    }
}
