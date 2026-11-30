//! Python bindings of sealwax: the native module `sealwax._native`, which the package `sealwax`
//! re-exports (`python/sealwax/__init__.py`).
//!
//! Heavy work runs with the interpreter detached, so several threads (task-queue workers) can work in
//! parallel. A panic that escapes the Rust code becomes a `PdfError`, never PyO3's
//! `PanicException`, which `except Exception` does not catch.
//!
//! `Document` is one class whose methods are written by subject, a module each (PyO3's
//! `multiple-pymethods`): a new method goes to the module of its subject, or to a new one.

mod annotations;
mod attachments;
mod convert;
mod document;
mod drawing;
mod errors;
mod field_edit;
mod fields;
mod flatten;
mod limits;
mod metadata;
mod pages;
mod pdfa;
mod photos;
mod redaction;
mod render;
mod signing;
mod text;
mod xfdf;

use std::collections::BTreeMap;

use pyo3::prelude::*;
use pyo3::types::PyDict;

fn counts<'py>(py: Python<'py>, map: &BTreeMap<String, usize>) -> PyResult<Bound<'py, PyDict>> {
    let dict = PyDict::new(py);
    for (key, value) in map {
        dict.set_item(key, value)?;
    }
    Ok(dict)
}

/// Drop what this thread keeps of the documents it read and rendered last: the fonts its glyphs,
/// drawings and tagging parsed, what its renders parsed and drew, and the documents with them.
/// Reading or rendering another document replaces them anyway; call this when a thread is done
/// with a large document it will not read again.
#[pyfunction]
fn release_cache() {
    pdf::text::release_cache();
    pdf::raster::release_cache();
}

#[pymodule]
#[pyo3(name = "_native")]
fn native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add_function(wrap_pyfunction!(release_cache, m)?)?;
    errors::register(m)?;
    limits::register(m)?;
    document::register(m)?;
    pages::register(m)?;
    flatten::register(m)?;
    xfdf::register(m)?;
    photos::register(m)?;
    redaction::register(m)?;
    pdfa::register(m)?;
    signing::register(m)?;
    convert::register(m)?;
    Ok(())
}
