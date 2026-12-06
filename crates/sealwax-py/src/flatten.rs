//! Flattening: fields and annotations drawn into their pages, the template a form leaves once
//! what was filled is taken away, and what annotations taken out of pages leave in the structure
//! tree.

use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict};

use crate::counts;
use crate::document::Document;
use crate::errors::run;
use crate::limits::{Limits, options};

pub(crate) fn flattened_dict<'py>(
    py: Python<'py>,
    flattened: &pdf::annots::Flattened,
) -> PyResult<Bound<'py, PyDict>> {
    let dict = PyDict::new(py);
    dict.set_item("painted", flattened.painted)?;
    dict.set_item("drawn", flattened.drawn)?;
    dict.set_item("links_kept", flattened.links_kept)?;
    dict.set_item("dropped", counts(py, &flattened.dropped)?)?;
    dict.set_item("characters_replaced", flattened.characters_replaced)?;
    Ok(dict)
}

/// `pdf_content` with every annotation but links flattened into its page and the form taken
/// out, with the signature permissions (`/Perms`) and validation data (`/DSS`).
#[pyfunction]
#[pyo3(signature = (pdf_content, *, limits=None))]
fn flatten_bytes<'py>(
    py: Python<'py>,
    pdf_content: Vec<u8>,
    limits: Option<PyRef<'_, Limits>>,
) -> PyResult<Bound<'py, PyBytes>> {
    let options = options(None, None, limits.as_deref());
    let saved = run(py, || {
        let mut doc = pdf::Document::open(pdf_content, &options)?;
        pdf::annots::flatten(&mut doc)?;
        Ok(doc.save(&pdf::SaveOptions::default())?)
    })?;
    Ok(PyBytes::new(py, &saved))
}

#[pymethods]
impl Document {
    /// Flatten every annotation but links into its page, and take the form out; with
    /// `fields_only`, the form's widgets alone, every other annotation (comments, highlights,
    /// links) kept as it is. The signature permissions (`/Perms`) and validation data (`/DSS`) go
    /// with the form; when that takes signature data out, `save_incremental()` is refused from
    /// then on. Returns what was done: `painted`, `drawn`, `links_kept`, `dropped`
    /// (by subtype), `characters_replaced`.
    #[pyo3(signature = (*, fields_only=false))]
    fn flatten<'py>(&mut self, py: Python<'py>, fields_only: bool) -> PyResult<Bound<'py, PyDict>> {
        let inner = &mut self.inner;
        let flattened = run(py, || {
            Ok(if fields_only {
                pdf::annots::flatten_fields(inner)?
            } else {
                pdf::annots::flatten(inner)?
            })
        })?;
        flattened_dict(py, &flattened)
    }

    /// Make the document a template: every field cleared with its empty appearance drawn, the
    /// XFA form taken out, the annotations a person added over the pages taken out (markup and
    /// their pop-ups; links and widgets stay) unless `keep_annotations`, the information's title
    /// set to `title`, its author, subject and keywords and the XMP metadata taken out. What was
    /// replaced is left out of a full `save()`. Signatures go as with `remove_signatures`, the
    /// certification's lock and validation data with them, and `save_incremental()` is then
    /// refused. Returns `fields` (cleared) and
    /// `annotations_removed`. What the pages' content draws is left as it is.
    #[pyo3(signature = (title, *, keep_annotations = false))]
    fn clear_template<'py>(
        &mut self,
        py: Python<'py>,
        title: &str,
        keep_annotations: bool,
    ) -> PyResult<Bound<'py, PyDict>> {
        let options = pdf::annots::TemplateOptions::new(title).keep_annotations(keep_annotations);
        let inner = &mut self.inner;
        let cleared = run(py, || Ok(pdf::annots::clear_template(inner, &options)?))?;
        let dict = PyDict::new(py);
        dict.set_item("fields", cleared.fields)?;
        dict.set_item("annotations_removed", cleared.annotations_removed)?;
        Ok(dict)
    }

    /// What `clear_template` would clear or take out: `pages`, `fields` (each name once) and
    /// `annotations` (added by a person over the pages).
    fn template_content<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let inner = &self.inner;
        let content = run(py, || Ok(pdf::annots::template_content(inner)?))?;
        let dict = PyDict::new(py);
        dict.set_item("pages", content.pages)?;
        dict.set_item("fields", content.fields)?;
        dict.set_item("annotations", content.annotations)?;
        Ok(dict)
    }

    /// After another engine flattened the form: take out the widgets it left because they are
    /// hidden (`Hidden` or `NoView`), then the form itself, which still holds the values, with
    /// the signature permissions (`/Perms`) and validation data (`/DSS`): a full save leaves out
    /// what nothing reaches any more, and when signature data went, `save_incremental()` is
    /// refused from then on. Returns the widgets taken out. `PdfError`
    /// when a page still holds a visible widget (the flattening did not happen): nothing is
    /// changed then.
    fn clear_flattened_form(&mut self, py: Python<'_>) -> PyResult<usize> {
        let inner = &mut self.inner;
        run(py, || Ok(inner.clear_flattened_form()?))
    }

    /// Take out of a tagged document's structure tree what ties it to annotations no page lists
    /// any more, after they were taken out by other means than sealwax's: the references to
    /// them, the elements that leaves without kids, and their entries in the parent tree. A full
    /// save then leaves the annotations out, and what they hold. sealwax's own operations
    /// (flattening, redaction, `clear_template`, `remove_signatures`, `clear_flattened_form`)
    /// already do it. Returns how many references were taken out. `PdfLimitError` for a structure
    /// tree past what sealwax walks (rather than references left behind), `PdfTimeoutError` past
    /// the document's deadline.
    fn untie_removed_annotations(&mut self, py: Python<'_>) -> PyResult<usize> {
        let inner = &mut self.inner;
        run(py, || Ok(inner.untie_removed_annotations()?))
    }
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(flatten_bytes, m)?)?;
    Ok(())
}
