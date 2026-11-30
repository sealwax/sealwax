//! Pages: their geometry, and the documents made by taking, turning, arranging and merging them.

use std::path::PathBuf;

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict};

use crate::document::Document;
use crate::errors::{Failure, run};
use crate::limits::{Limits, options};

/// The geometry a page declares: user-space points, bottom-left origin.
#[pyclass(frozen, get_all, module = "sealwax")]
#[derive(Debug, Clone)]
struct PageGeometry {
    /// 1-based page number.
    page_number: usize,
    /// (x1, y1, x2, y2), clipped to the media box.
    crop_box: (f64, f64, f64, f64),
    /// (x1, y1, x2, y2).
    media_box: (f64, f64, f64, f64),
    /// 0, 90, 180 or 270.
    rotation: u16,
    /// 1.0 when the page declares none.
    user_unit: f64,
}

#[pymethods]
impl PageGeometry {
    fn __repr__(&self) -> String {
        format!(
            "PageGeometry(page_number={}, crop_box={:?}, media_box={:?}, rotation={}, user_unit={})",
            self.page_number, self.crop_box, self.media_box, self.rotation, self.user_unit
        )
    }
}

impl From<pdf::PageGeometry> for PageGeometry {
    fn from(page: pdf::PageGeometry) -> Self {
        Self {
            page_number: page.page_number,
            crop_box: page.crop_box.to_tuple(),
            media_box: page.media_box.to_tuple(),
            rotation: page.rotation.degrees(),
            user_unit: page.user_unit,
        }
    }
}

/// `doc` saved in full, then rewritten smaller (as `optimize`), read again with `limits`.
pub(crate) fn compact(doc: &pdf::Document, limits: &pdf::Limits) -> Result<Vec<u8>, Failure> {
    let saved = doc.save(&pdf::SaveOptions::default())?;
    let options = pdf::OpenOptions::default()
        .limits(*limits)
        .max_file_bytes(usize::MAX);
    Ok(pdf::optimize(&saved, &options)?.data)
}

/// The PDFs `pdf_contents` opened with `limits`; an error names the source (1-based).
fn open_sources(
    pdf_contents: Vec<Vec<u8>>,
    limits: &pdf::Limits,
    refuse_encrypted: bool,
) -> Result<Vec<pdf::Document>, Failure> {
    let options = pdf::OpenOptions::default()
        .limits(*limits)
        .refuse_encrypted(refuse_encrypted);
    let mut sources = Vec::with_capacity(pdf_contents.len());
    for (index, data) in pdf_contents.into_iter().enumerate() {
        let doc =
            pdf::Document::open(data, &options).map_err(|error| pdf::annots::Error::Source {
                position: index + 1,
                error: Box::new(error.into()),
            })?;
        sources.push(doc);
    }
    Ok(sources)
}

/// The number of pages of the PDF at `input_path`.
///
/// Raises PdfReadError when the PDF is malformed or encrypted with a password.
#[pyfunction]
#[pyo3(signature = (input_path, *, limits=None))]
fn count(
    py: Python<'_>,
    input_path: PathBuf,
    limits: Option<PyRef<'_, Limits>>,
) -> PyResult<usize> {
    let options = options(None, None, limits.as_deref());
    run(py, || {
        Ok(pdf::Document::open_path(&input_path, &options)?.page_count())
    })
}

/// The geometry of every page of a PDF given as bytes, in page order.
///
/// Raises PdfReadError when the PDF is malformed, encrypted with a password, or has no page or
/// more than `max_pages`; the page count is checked before any page is read.
#[pyfunction]
#[pyo3(signature = (pdf_content, max_pages, *, limits=None))]
fn read_geometry(
    py: Python<'_>,
    pdf_content: Vec<u8>,
    max_pages: usize,
    limits: Option<PyRef<'_, Limits>>,
) -> PyResult<Vec<PageGeometry>> {
    let options = options(None, Some((1, max_pages)), limits.as_deref());
    let pages = run(py, || {
        Ok(pdf::Document::open(pdf_content, &options)?.geometry())
    })?;
    Ok(pages.into_iter().map(PageGeometry::from).collect())
}

/// The documents merged into one, in order, each flattened first. With `flatten=False`, their
/// forms are kept instead, each document's fields renamed `name (2)`, `name (3)`... when an
/// earlier document has a field of that name. An error names the source (1-based) it came from.
/// With `refuse_encrypted`, an encrypted source is refused (PdfEncryptedError).
#[pyfunction]
#[pyo3(signature = (pdf_contents, *, flatten=true, limits=None, refuse_encrypted=false))]
fn merge_bytes<'py>(
    py: Python<'py>,
    pdf_contents: Vec<Vec<u8>>,
    flatten: bool,
    limits: Option<PyRef<'_, Limits>>,
    refuse_encrypted: bool,
) -> PyResult<Bound<'py, PyBytes>> {
    let bounds = limits
        .as_deref()
        .map_or_else(pdf::Limits::default, Limits::counted_from_now);
    let saved = run(py, || {
        let sources = open_sources(pdf_contents, &bounds, refuse_encrypted)?;
        if flatten {
            let (merged, _) = pdf::annots::merge(sources)?;
            return Ok(merged.save(&pdf::SaveOptions::default())?);
        }
        let borrowed: Vec<&pdf::Document> = sources.iter().collect();
        let picks: Vec<pdf::PagePick> = sources
            .iter()
            .enumerate()
            .flat_map(|(index, doc)| {
                (0..doc.page_count()).map(move |page| pdf::PagePick::new(index, page, 0))
            })
            .collect();
        let merged = pdf::Document::compose(&borrowed, &picks, true)?;
        Ok(merged.save(&pdf::SaveOptions::default())?)
    })?;
    Ok(PyBytes::new(py, &saved))
}

#[pymethods]
impl Document {
    /// The geometry of every page, in page order.
    fn geometry(&self, py: Python<'_>) -> PyResult<Vec<PageGeometry>> {
        let inner = &self.inner;
        let pages = run(py, || Ok(inner.geometry()))?;
        Ok(pages.into_iter().map(PageGeometry::from).collect())
    }

    /// Add a blank page of `width` by `height` points (A4, PyMuPDF's 595 by 842, by default)
    /// after the others; returns its index (from 0). `ValueError` for a side not between 1 and
    /// 14,400 points.
    #[pyo3(signature = (width=595.0, height=842.0))]
    fn add_page(&mut self, py: Python<'_>, width: f64, height: f64) -> PyResult<usize> {
        let inner = &mut self.inner;
        run(py, || Ok(inner.add_page(width, height)?))
    }

    /// Give page `page_index` (from 0) the crop box `rect` (x1, y1, x2, y2): from the top-left
    /// corner of its media box, y down, unrotated, in points, as PyMuPDF's `set_cropbox` takes
    /// it. What lies outside the media box is left out. `ValueError` for a page the document
    /// does not have, or a box that leaves nothing of the page.
    fn set_crop_box(
        &mut self,
        py: Python<'_>,
        page_index: usize,
        rect: (f64, f64, f64, f64),
    ) -> PyResult<()> {
        let media_box = self
            .inner
            .geometry()
            .get(page_index)
            .map(|page| page.media_box)
            .ok_or_else(|| PyValueError::new_err("page index out of range"))?;
        let user = pdf::Rect::from_corners(
            media_box.x1 + rect.0,
            media_box.y2 - rect.1,
            media_box.x1 + rect.2,
            media_box.y2 - rect.3,
        );
        let inner = &mut self.inner;
        run(py, || Ok(inner.set_crop_box(page_index, user)?))
    }

    /// Give page `page_index` (from 0) the user unit `unit` (`/UserUnit`): the size of a unit of
    /// its space, in multiples of 1/72 inch, as `geometry()` reads it back. Positions given to
    /// the other methods stay in units of its space, as its boxes: a reader shows the page `unit`
    /// times as large. 1, the default, takes the entry away. `ValueError` for a page the document
    /// does not have, or a unit that is not a finite number above 0.
    fn set_user_unit(&mut self, py: Python<'_>, page_index: usize, unit: f64) -> PyResult<()> {
        let inner = &mut self.inner;
        run(py, || Ok(inner.set_user_unit(page_index, unit)?))
    }

    /// The label each page is shown with ("i", "ii", "1", "A-1"), in page order; None when the
    /// document gives none (readers then show the pages' numbers).
    fn page_labels(&self, py: Python<'_>) -> PyResult<Option<Vec<String>>> {
        let inner = &self.inner;
        run(py, || Ok(inner.page_labels()?))
    }

    /// Pages `[start, stop)` (from 0; at least one) in a new PDF, saved compressed: each page with
    /// its contents, resources and annotations (links kept; one to a page left out leads
    /// nowhere). The outline, the form and the structure tree are left behind. `ValueError` for
    /// a range the document does not have.
    fn extract_pages<'py>(
        &self,
        py: Python<'py>,
        start: usize,
        stop: usize,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let inner = &self.inner;
        let data = run(py, || {
            let extracted = inner.extract_pages(start..stop)?;
            let saved = extracted.save(&pdf::SaveOptions::default())?;
            let options = pdf::OpenOptions::default()
                .limits(*inner.limits())
                .max_file_bytes(usize::MAX);
            Ok(pdf::optimize(&saved, &options)?.data)
        })?;
        Ok(PyBytes::new(py, &data))
    }

    /// Turn pages where they are, `turns` a list of (page index from 0, quarter turns clockwise,
    /// negative counterclockwise): `/Rotate` changes, the document keeps everything it has
    /// (outline, structure, information), unlike `arrange`. A page named twice turns twice.
    /// `ValueError` for a page the document does not have, nothing turned then.
    fn rotate_pages(&mut self, py: Python<'_>, turns: Vec<(usize, i32)>) -> PyResult<()> {
        let inner = &mut self.inner;
        run(py, || Ok(inner.rotate_pages(&turns)?))
    }

    /// A new PDF of this document's pages `pages`, in that order, saved compressed: each entry a
    /// page index (from 0) or a (page index, quarter turns) pair, the quarter turns (clockwise;
    /// counterclockwise when negative) added to the page's rotation. Turning, deleting, moving,
    /// reordering and taking out pages are each one arrangement. The form comes along for the
    /// pages kept, each field with its widgets on them; nothing of the pages left out is copied.
    /// `ValueError` for an empty list, a page the document does not have, or a page twice.
    fn arrange<'py>(
        &self,
        py: Python<'py>,
        pages: Vec<Bound<'py, PyAny>>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let mut wanted = Vec::with_capacity(pages.len());
        for page in &pages {
            wanted.push(if let Ok(index) = page.extract::<usize>() {
                (index, 0)
            } else if let Ok(pair) = page.extract::<(usize, i32)>() {
                pair
            } else {
                return Err(PyValueError::new_err(
                    "each page is an index or an (index, quarter turns) pair",
                ));
            });
        }
        let inner = &self.inner;
        let data = run(py, || compact(&inner.arrange(&wanted)?, inner.limits()))?;
        Ok(PyBytes::new(py, &data))
    }

    /// A new PDF, saved compressed, of this document's pages with every page of the PDFs
    /// `pdf_contents` inserted before page `at` (from 0; the page count to append), one document
    /// after the other, opened with this document's limits. The forms come along; a field an
    /// inserted document names as an earlier one does is renamed `name (2)`, `name (3)`...
    /// `ValueError` when `at` is past the last page; an error reading an inserted PDF names it
    /// (1-based).
    #[pyo3(signature = (at, pdf_contents, *, refuse_encrypted = false))]
    fn insert_pages<'py>(
        &self,
        py: Python<'py>,
        at: usize,
        pdf_contents: Vec<Vec<u8>>,
        refuse_encrypted: bool,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let inner = &self.inner;
        let data = run(py, || {
            let others = open_sources(pdf_contents, inner.limits(), refuse_encrypted)?;
            let borrowed: Vec<&pdf::Document> = others.iter().collect();
            compact(&inner.insert(at, &borrowed)?, inner.limits())
        })?;
        Ok(PyBytes::new(py, &data))
    }

    /// Write onto each page the media box, crop box and rotation it inherits from its page tree
    /// and does not hold itself, for an engine that does not look for them there (PDFium's
    /// flattening writes US Letter where a page holds no box). A document whose pages inherit
    /// none is left as it is. Returns the pages changed.
    fn own_page_boxes(&mut self, py: Python<'_>) -> PyResult<usize> {
        let inner = &mut self.inner;
        run(py, || Ok(inner.own_page_boxes()?))
    }

    /// Check that interpreting the pages (rendering, tagging) stays within the limits, without
    /// interpreting them; raises PdfLimitError otherwise. Returns the most a page spent on each
    /// bound.
    fn check_pages<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let inner = &self.inner;
        let peaks = run(py, || Ok(inner.check_pages()?))?;
        let dict = PyDict::new(py);
        dict.set_item("operators", peaks.operators)?;
        dict.set_item("shown_bytes", peaks.shown_bytes)?;
        dict.set_item("page_cost", peaks.page_cost)?;
        dict.set_item("image_pixels", peaks.image_pixels)?;
        dict.set_item("mesh_bytes", peaks.mesh_bytes)?;
        dict.set_item("code_range", peaks.code_range)?;
        dict.set_item("stream_bytes", peaks.stream_bytes)?;
        dict.set_item("dash_period", peaks.dash_period)?;
        dict.set_item("annotations", peaks.annotations)?;
        Ok(dict)
    }
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<PageGeometry>()?;
    m.add_function(wrap_pyfunction!(count, m)?)?;
    m.add_function(wrap_pyfunction!(read_geometry, m)?)?;
    m.add_function(wrap_pyfunction!(merge_bytes, m)?)?;
    Ok(())
}
