//! `Document`: opened and saved; and the function that rewrites a whole file smaller.

use js_sys::Uint8Array;
use sealwax_core::{Document as CoreDocument, OpenOptions, SaveOptions, XrefFormat};
use wasm_bindgen::prelude::*;

use crate::errors::{argument, core_error};
use crate::limits::{limits, open_options};
use crate::values::{bytes, get};

fn save_options(options: Option<JsValue>) -> Result<SaveOptions, JsValue> {
    let format = match options.as_ref().and_then(|o| get(o, "xref")) {
        None => XrefFormat::Stream,
        Some(xref) => match xref.as_string().as_deref() {
            Some("stream") => XrefFormat::Stream,
            Some("table") => XrefFormat::Table,
            _ => return Err(argument("xref must be \"stream\" or \"table\"")),
        },
    };
    let save = SaveOptions::default().xref(format);
    match options.as_ref().and_then(|o| get(o, "encryption")) {
        None => Ok(save),
        Some(encryption) if encryption.as_string().as_deref() == Some("keep") => {
            let mut seed = [0; 32];
            random_values(&mut seed)?;
            Ok(save.keep_encryption(seed))
        }
        Some(_) => Err(argument("encryption must be \"keep\"")),
    }
}

#[wasm_bindgen]
extern "C" {
    /// Web Crypto, in a page, a worker and Node: random bytes from a secure source.
    #[wasm_bindgen(js_namespace = crypto, js_name = getRandomValues, catch)]
    fn random_values(bytes: &mut [u8]) -> Result<(), JsValue>;
}

/// An opened PDF document.
#[wasm_bindgen]
#[derive(Debug)]
pub struct Document {
    pub(crate) inner: CoreDocument,
}

impl Drop for Document {
    fn drop(&mut self) {
        // What the thread keeps of the document it read and rendered last holds that document's
        // bytes: it goes with any document freed, which may be that one.
        sealwax_raster::release_cache();
        sealwax_text::release_cache();
    }
}

/// The PDF in `data` rewritten smaller, losslessly, or as it was when it is encrypted, signed, or
/// not made smaller.
///
/// # Errors
/// A `PdfError`.
#[wasm_bindgen(js_name = optimizeBytes)]
pub fn optimize_bytes(
    data: &[u8],
    #[wasm_bindgen(unchecked_optional_param_type = "{ limits?: Limits }")] options: Option<JsValue>,
) -> Result<Uint8Array, JsValue> {
    let options =
        OpenOptions::default().limits(limits(options.as_ref().and_then(|o| get(o, "limits")))?);
    sealwax_core::optimize(data, &options)
        .map(|optimized| bytes(&optimized.data))
        .map_err(|error| core_error(&error))
}

#[wasm_bindgen]
impl Document {
    /// Open the PDF in `data` (copied).
    #[wasm_bindgen(js_name = fromBytes)]
    pub fn from_bytes(
        data: &[u8],
        #[wasm_bindgen(unchecked_optional_param_type = "OpenOptions")] options: Option<JsValue>,
    ) -> Result<Document, JsValue> {
        let options = open_options(options)?;
        CoreDocument::open(data.to_vec(), &options)
            .map(|inner| Self { inner })
            .map_err(|error| core_error(&error))
    }

    /// The number of pages.
    #[wasm_bindgen(js_name = pageCount)]
    #[must_use]
    pub fn page_count(&self) -> usize {
        self.inner.page_count()
    }

    /// Whether the document changed since it was opened.
    #[wasm_bindgen(js_name = isModified)]
    #[must_use]
    pub fn is_modified(&self) -> bool {
        self.inner.is_modified()
    }

    /// The document saved in full: every reachable object rewritten and renumbered, decrypted, or
    /// encrypted as the document came with `encryption: "keep"`.
    ///
    /// # Errors
    /// A `PdfError` when it cannot be saved, a `PdfEncryptionNotKeptError` when its encryption
    /// cannot be kept.
    pub fn save(
        &self,
        #[wasm_bindgen(unchecked_optional_param_type = "SaveOptions")] options: Option<JsValue>,
    ) -> Result<Uint8Array, JsValue> {
        let options = save_options(options)?;
        self.inner
            .save(&options)
            .map(|data| bytes(&data))
            .map_err(|error| core_error(&error))
    }

    /// The document with what changed appended as an incremental update: the input's bytes
    /// first, unchanged (signatures stay valid).
    ///
    /// # Errors
    /// A `PdfError` when it cannot be saved.
    #[wasm_bindgen(js_name = saveIncremental)]
    pub fn save_incremental(&self) -> Result<Uint8Array, JsValue> {
        self.inner
            .save_incremental()
            .map(|data| bytes(&data))
            .map_err(|error| core_error(&error))
    }
}
