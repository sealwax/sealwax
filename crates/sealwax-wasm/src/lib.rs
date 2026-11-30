//! sealwax for browsers and web views: WebAssembly bindings, built by `build.sh` into the npm
//! package `sealwax`. Bytes in, bytes out, as the Python package; errors are the package's own
//! classes (`PdfError` and those under it, from `js/errors.js`), and never quote a document's
//! content.
//!
//! A panic cannot unwind on this target: where the native library catches one (a page hayro
//! cannot interpret), the module traps instead, and its instance should be dropped (a worker
//! restarted).
//!
//! `Document` is one class whose methods are written by subject, a module each: a new method
//! goes to the module of its subject, or to a new one, and its TypeScript types to `types.rs`.

mod annotations;
mod attachments;
mod document;
mod errors;
mod field_edit;
mod fields;
mod flatten;
mod limits;
mod metadata;
mod pages;
mod photos;
mod redaction;
mod render;
mod text;
mod types;
mod values;
mod xfdf;

use wasm_bindgen::prelude::*;

// What the crate exported before it had modules, by the same names.
pub use document::{Document, optimize_bytes};
pub use flatten::flatten_bytes;
pub use pages::merge_bytes;
pub use photos::photos_to_pdf;
pub use redaction::has_redaction_marks;
pub use xfdf::xfdf_for;

/// Panic, for the package's tests of what follows a panic (`SealwaxCrashedError`, `reset()`).
///
/// # Panics
/// Always.
#[wasm_bindgen(js_name = __panicForTests, skip_typescript)]
#[allow(clippy::panic)]
pub fn panic_for_tests() {
    panic!("asked for");
}

/// The version of sealwax.
#[wasm_bindgen]
#[must_use]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}
