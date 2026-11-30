//! Conversion to PDF/A.

use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict};

use crate::counts;
use crate::document::Document;
use crate::errors::{Failure, run};
use crate::limits::{Limits, options};

fn pdfa_dict<'py>(py: Python<'py>, report: &pdf::pdfa::Report) -> PyResult<Bound<'py, PyDict>> {
    let dict = PyDict::new(py);
    dict.set_item("changes", counts(py, report.changes())?)?;
    dict.set_item("residual", counts(py, report.residual())?)?;
    Ok(dict)
}

fn pdfa_options(level: &str, language: Option<String>) -> Result<pdf::pdfa::Options, Failure> {
    let level = match level {
        "3a" | "a" => pdf::pdfa::Level::A,
        "3u" | "u" => pdf::pdfa::Level::U,
        "3b" | "b" => pdf::pdfa::Level::B,
        _ => {
            return Err(Failure::Value(
                "level must be \"3a\", \"3u\" or \"3b\"".to_owned(),
            ));
        }
    };
    let mut options = pdf::pdfa::Options::new(level);
    if let Some(tag) = language {
        options = options.language(tag);
    }
    Ok(options)
}

/// Convert `doc` to PDF/A and save it; `doc` must not have been changed since it was opened.
fn convert_and_save(
    doc: &mut pdf::Document,
    options: &pdf::pdfa::Options,
) -> Result<(Vec<u8>, pdf::pdfa::Report), Failure> {
    let report = pdf::pdfa::convert(doc, options).map_err(Failure::Pdfa)?;
    Ok((doc.save(&pdf::SaveOptions::default())?, report))
}

/// `pdf_content` converted to PDF/A-3 at `level` ("3a", "3u" or "3b"), and what the
/// conversion did: `changes` and `residual`,
/// counts by kind. Raises PdfAError when the conversion cannot be made; never returns the input
/// unconverted.
#[pyfunction]
#[pyo3(signature = (pdf_content, *, level="3a", language=None, limits=None))]
fn pdfa_convert<'py>(
    py: Python<'py>,
    pdf_content: Vec<u8>,
    level: &str,
    language: Option<String>,
    limits: Option<PyRef<'_, Limits>>,
) -> PyResult<(Bound<'py, PyBytes>, Bound<'py, PyDict>)> {
    let pdfa = pdfa_options(level, language).map_err(|f| f.into_py_err(py))?;
    let options = options(None, None, limits.as_deref());
    let (saved, report) = run(py, || {
        let mut doc = pdf::Document::open(pdf_content, &options)?;
        convert_and_save(&mut doc, &pdfa)
    })?;
    Ok((PyBytes::new(py, &saved), pdfa_dict(py, &report)?))
}

#[pymethods]
impl Document {
    /// Convert the document to PDF/A-3 in place, at `level` "3a" (default), "3u" or "3b".
    /// `language` is the language of a document that declares none (`fr-CA`). The document
    /// must not have been changed since it was opened: save it and open it again first.
    /// Returns `changes` and `residual`, counts by kind (an empty `residual`: expected to
    /// conform).
    #[pyo3(signature = (*, level="3a", language=None))]
    fn convert_to_pdfa<'py>(
        &mut self,
        py: Python<'py>,
        level: &str,
        language: Option<String>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let options = pdfa_options(level, language).map_err(|f| f.into_py_err(py))?;
        let inner = &mut self.inner;
        let report = run(py, || {
            pdf::pdfa::convert(inner, &options).map_err(Failure::Pdfa)
        })?;
        pdfa_dict(py, &report)
    }
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(pdfa_convert, m)?)?;
    Ok(())
}
