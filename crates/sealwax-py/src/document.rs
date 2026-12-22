//! `Document`: opened, made, saved; and the functions that rewrite a whole file.

use std::path::PathBuf;

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyBytes;

use crate::errors::run;
use crate::limits::{Limits, options};

/// An opened PDF document. What changes it (flattening, XFDF, conversion) changes it in memory;
/// `save` gives the bytes.
#[pyclass(module = "sealwax")]
#[derive(Debug)]
pub(crate) struct Document {
    pub(crate) inner: pdf::Document,
}

/// Every page rendered to one gray image at `dpi` (lower for a page longer than 3,400 pixels),
/// in a new PDF of as many pages.
#[pyfunction]
#[pyo3(signature = (pdf_content, *, dpi=200.0, limits=None))]
fn grayscale<'py>(
    py: Python<'py>,
    pdf_content: Vec<u8>,
    dpi: f32,
    limits: Option<PyRef<'_, Limits>>,
) -> PyResult<Bound<'py, PyBytes>> {
    if !(dpi.is_finite() && dpi > 0.0) {
        return Err(PyValueError::new_err("dpi must be a finite number > 0"));
    }
    let options = options(None, None, limits.as_deref());
    let gray = run(py, || {
        Ok(pdf::raster::grayscale(&pdf_content, dpi, &options)?)
    })?;
    Ok(PyBytes::new(py, &gray))
}

/// `pdf_content` rewritten smaller, losslessly, or as it was when it is encrypted, signed, or
/// not made smaller.
#[pyfunction]
#[pyo3(signature = (pdf_content, *, limits=None))]
fn optimize<'py>(
    py: Python<'py>,
    pdf_content: Vec<u8>,
    limits: Option<PyRef<'_, Limits>>,
) -> PyResult<Bound<'py, PyBytes>> {
    let options = options(None, None, limits.as_deref());
    let optimized = run(py, || Ok(pdf::optimize(&pdf_content, &options)?))?;
    Ok(PyBytes::new(py, &optimized.data))
}

#[pymethods]
impl Document {
    /// Open a document from its bytes.
    ///
    /// `page_count` is an inclusive (min, max) range: outside it, PdfReadError is raised.
    /// `limits` bounds what processing it may spend (default: the calibrated bounds, no timeout).
    /// With `refuse_encrypted`, an encrypted document raises PdfEncryptedError, even one that
    /// opens without a password: sealwax saves documents unencrypted.
    #[staticmethod]
    #[pyo3(signature = (data, *, password=None, page_count=None, limits=None, refuse_encrypted=false))]
    fn from_bytes(
        py: Python<'_>,
        data: Vec<u8>,
        password: Option<String>,
        page_count: Option<(usize, usize)>,
        limits: Option<PyRef<'_, Limits>>,
        refuse_encrypted: bool,
    ) -> PyResult<Self> {
        let options =
            options(password, page_count, limits.as_deref()).refuse_encrypted(refuse_encrypted);
        run(py, || Ok(pdf::Document::open(data, &options)?)).map(|inner| Self { inner })
    }

    /// Open the document stored at `path`.
    #[staticmethod]
    #[pyo3(signature = (path, *, password=None, page_count=None, limits=None, refuse_encrypted=false))]
    fn open(
        py: Python<'_>,
        path: PathBuf,
        password: Option<String>,
        page_count: Option<(usize, usize)>,
        limits: Option<PyRef<'_, Limits>>,
        refuse_encrypted: bool,
    ) -> PyResult<Self> {
        let options =
            options(password, page_count, limits.as_deref()).refuse_encrypted(refuse_encrypted);
        run(py, || Ok(pdf::Document::open_path(&path, &options)?)).map(|inner| Self { inner })
    }

    /// Number of pages.
    #[getter]
    fn page_count(&self) -> usize {
        self.inner.page_count()
    }

    /// Whether the document was changed since it was opened.
    #[getter]
    fn is_modified(&self) -> bool {
        self.inner.is_modified()
    }

    /// The document saved in full: every reachable object rewritten and renumbered, decrypted
    /// unless `encryption` says otherwise.
    ///
    /// `xref` is "stream" (cross-reference stream and object streams, the default) or "table".
    /// With `encryption` ("rc4-128", "aes-128" or "aes-256"), it is saved encrypted with the
    /// standard security handler (prefer "aes-256": PDF 2.0 deprecates the other two, kept for
    /// older readers): `owner_password` (required, not empty) grants everything;
    /// `user_password` is asked to open it (empty, the default: it opens without one), and
    /// grants `permissions`, PyMuPDF's and the PDF's bits (4 print, 8 modify, 16 copy, 32
    /// annotate, 256 fill forms, 512 extract for accessibility, 1024 assemble, 2048 print in
    /// high quality; all by default). `ValueError` for an encryption, a password or permissions
    /// it cannot take.
    ///
    /// With `encryption` "keep", it is saved with the encryption it came with, its passwords and
    /// what its issuer allows unchanged. One that was not encrypted is saved so, and that is what
    /// the bytes of `arrange` and `rebuilt_for_redaction` are, even made from an encrypted one.
    /// PdfEncryptionNotKeptError when it asks for a password to open, even if it was given, or is
    /// not encrypted, all of it, with RC4, AES-128 or AES-256.
    #[pyo3(signature = (*, xref="stream", encryption=None, owner_password=None, user_password="", permissions=None))]
    fn save<'py>(
        &self,
        py: Python<'py>,
        xref: &str,
        encryption: Option<&str>,
        owner_password: Option<String>,
        user_password: &str,
        permissions: Option<u32>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let format = match xref {
            "stream" => pdf::XrefFormat::Stream,
            "table" => pdf::XrefFormat::Table,
            _ => {
                return Err(PyValueError::new_err(
                    "xref must be \"stream\" or \"table\"",
                ));
            }
        };
        let options = pdf::SaveOptions::default().xref(format);
        let anew = owner_password.is_some() || !user_password.is_empty() || permissions.is_some();
        let options = match encryption {
            Some("keep") if anew => {
                return Err(PyValueError::new_err(
                    "a document that keeps its encryption keeps its passwords and permissions",
                ));
            }
            Some("keep") => options.keep_encryption(random_seed(py)?),
            Some(name) => options.encrypt(pdf::Encrypt {
                cipher: cipher(name)?,
                owner_password: owner_password
                    .filter(|password| !password.is_empty())
                    .ok_or_else(|| {
                        PyValueError::new_err("an encrypted save needs an owner password")
                    })?,
                user_password: user_password.to_owned(),
                permissions: permissions.unwrap_or(pdf::PERMISSIONS),
                seed: random_seed(py)?,
            }),
            None if anew => {
                return Err(PyValueError::new_err(
                    "passwords and permissions go with an encryption",
                ));
            }
            None => options,
        };
        let inner = &self.inner;
        let saved = run(py, || Ok(inner.save(&options)?))?;
        Ok(PyBytes::new(py, &saved))
    }

    /// The document with what changed appended as an incremental update: the input's bytes
    /// first, unchanged (signatures stay valid).
    fn save_incremental<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
        let inner = &self.inner;
        let saved = run(py, || Ok(inner.save_incremental()?))?;
        Ok(PyBytes::new(py, &saved))
    }

    /// A new document without pages, to build: add pages with `add_page`, then draw on them,
    /// add fields, an outline, information. Page readers see edits in memory. Saving needs at least one page.
    #[staticmethod]
    #[pyo3(signature = (*, limits=None))]
    fn new(py: Python<'_>, limits: Option<PyRef<'_, Limits>>) -> PyResult<Self> {
        let limits = limits.map_or_else(pdf::Limits::default, |limits| limits.counted_from_now());
        run(py, || Ok(pdf::Document::empty_with(limits)?)).map(|inner| Self { inner })
    }

    fn __repr__(&self) -> String {
        format!("Document(page_count={})", self.inner.page_count())
    }
}

/// The cipher `name` is that of.
fn cipher(name: &str) -> PyResult<pdf::Cipher> {
    match name {
        "rc4-128" => Ok(pdf::Cipher::Rc4),
        "aes-128" => Ok(pdf::Cipher::Aes128),
        "aes-256" => Ok(pdf::Cipher::Aes256),
        _ => Err(PyValueError::new_err(
            "encryption must be \"keep\", \"rc4-128\", \"aes-128\" or \"aes-256\"",
        )),
    }
}

/// Bytes from the system's source: file keys, salts and initialization vectors are drawn from them.
fn random_seed(py: Python<'_>) -> PyResult<[u8; 32]> {
    py.import("os")?.call_method1("urandom", (32,))?.extract()
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Document>()?;
    m.add_function(wrap_pyfunction!(grayscale, m)?)?;
    m.add_function(wrap_pyfunction!(optimize, m)?)?;
    Ok(())
}
