//! Pictures: placed on a page, added as pages, or made into a document.

use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict};

use crate::document::Document;
use crate::errors::run;
use crate::limits::Limits;

/// A new PDF of a page for each photo of `photos` (JPEG or PNG bytes), as
/// `Document.add_photo_pages` adds them, and the photos (from 0) that could not be read.
/// `ValueError` when none can be.
#[pyfunction]
#[pyo3(signature = (photos, *, limits=None))]
fn photos_to_pdf<'py>(
    py: Python<'py>,
    photos: Vec<Vec<u8>>,
    limits: Option<PyRef<'_, Limits>>,
) -> PyResult<(Bound<'py, PyBytes>, Vec<usize>)> {
    let bounds = limits
        .as_deref()
        .map_or_else(pdf::Limits::default, Limits::counted_from_now);
    let (data, unreadable) = run(py, || {
        let borrowed: Vec<&[u8]> = photos.iter().map(Vec::as_slice).collect();
        let (doc, report) = pdf::annots::photos_document(&borrowed, bounds)?;
        Ok((doc.save(&pdf::SaveOptions::default())?, report.unreadable))
    })?;
    Ok((PyBytes::new(py, &data), unreadable))
}

#[pymethods]
impl Document {
    /// Draw JPEG or PNG bytes in (left, bottom, right, top) in default PDF user space.
    /// The image is centered and fitted by default. Set keep_proportion=False to stretch it.
    #[pyo3(signature = (page_index, rect, data, *, keep_proportion=true))]
    fn insert_image(
        &mut self,
        py: Python<'_>,
        page_index: usize,
        rect: (f64, f64, f64, f64),
        data: &[u8],
        keep_proportion: bool,
    ) -> PyResult<()> {
        let rect = pdf::Rect {
            x1: rect.0,
            y1: rect.1,
            x2: rect.2,
            y2: rect.3,
        };
        let inner = &mut self.inner;
        run(py, || {
            Ok(pdf::annots::insert_image(
                inner,
                page_index,
                rect,
                data,
                keep_proportion,
            )?)
        })
    }

    /// Add a page for each photo of `photos` (JPEG or PNG bytes), in order, after the document's
    /// pages: a US Letter sheet, portrait or landscape as the photo shows, half an inch of margin,
    /// the photo centered and fitted without being stretched. A JPEG is embedded as it is, never
    /// encoded again; a PNG keeps its transparency; the orientation a phone writes in a JPEG's
    /// EXIF data becomes the page's rotation. Returns `added` (pages) and `unreadable` (the
    /// photos, from 0, that could not be read: not a JPEG or a PNG, damaged, or past the limits'
    /// `max_image_pixels`).
    fn add_photo_pages<'py>(
        &mut self,
        py: Python<'py>,
        photos: Vec<Vec<u8>>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let inner = &mut self.inner;
        let report = run(py, || {
            let borrowed: Vec<&[u8]> = photos.iter().map(Vec::as_slice).collect();
            Ok(pdf::annots::add_photo_pages(inner, &borrowed)?)
        })?;
        let dict = PyDict::new(py);
        dict.set_item("added", report.added)?;
        dict.set_item("unreadable", report.unreadable)?;
        Ok(dict)
    }
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(photos_to_pdf, m)?)?;
    Ok(())
}
