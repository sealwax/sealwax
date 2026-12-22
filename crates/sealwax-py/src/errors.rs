//! The exceptions of the package, and how a failure of the Rust code becomes one: the work runs
//! with the interpreter detached ([`run`]) and its error is turned into an exception once the
//! interpreter is back.

use std::panic::{AssertUnwindSafe, catch_unwind};

use pyo3::create_exception;
use pyo3::exceptions::{PyException, PyValueError};
use pyo3::prelude::*;

create_exception!(
    sealwax,
    PdfError,
    PyException,
    "A PDF operation failed; the message names the cause, never the document's content."
);

create_exception!(
    sealwax,
    PdfReadError,
    PdfError,
    "The PDF cannot be read: malformed, encrypted, pages missing, outside the accepted page \
     count, or past the limits."
);

create_exception!(
    sealwax,
    PdfPasswordError,
    PdfReadError,
    "The PDF is protected by a password that was not given, or not the right one."
);

create_exception!(
    sealwax,
    PdfLimitError,
    PdfReadError,
    "Processing the PDF would pass a bound of its limits. The attribute `limit` \
     names the bound (`max_stream_bytes`, `max_page_cost`...)."
);

create_exception!(
    sealwax,
    PdfTimeoutError,
    PdfLimitError,
    "The deadline of the limits (`timeout`) passed before the operation ended."
);

create_exception!(
    sealwax,
    XfdfError,
    PdfError,
    "The XFDF is not what a signing page writes, or an annotation or picture cannot be placed."
);

create_exception!(
    sealwax,
    PdfEncryptedError,
    PdfReadError,
    "The PDF is encrypted, and encrypted documents were refused (`refuse_encrypted`): a copy \
     of it would lose its protection."
);

create_exception!(
    sealwax,
    PdfEncryptionNotKeptError,
    PdfError,
    "The PDF cannot be saved with the encryption it came with (`encryption=\"keep\"`)."
);

create_exception!(
    sealwax,
    FieldNameTakenError,
    PdfError,
    "A field to create is named as one the form already has."
);

create_exception!(
    sealwax,
    PdfAError,
    PdfError,
    "The conversion to PDF/A cannot be made."
);

/// What went wrong in the Rust code, turned into an exception once the interpreter is back.
#[derive(Debug)]
pub(crate) enum Failure {
    Pdf(pdf::Error),
    Annots(pdf::annots::Error),
    Raster(pdf::raster::Error),
    Pdfa(pdf::Error),
    Sign(pdf::sign::Error),
    Convert(sealwax_convert::Error),
    Value(String),
    /// An exception a Python object raised (a signer, a client), kept as is.
    Python(PyErr),
}

impl From<pdf::Error> for Failure {
    fn from(error: pdf::Error) -> Self {
        Self::Pdf(error)
    }
}

impl From<pdf::annots::Error> for Failure {
    fn from(error: pdf::annots::Error) -> Self {
        Self::Annots(error)
    }
}

impl From<pdf::raster::Error> for Failure {
    fn from(error: pdf::raster::Error) -> Self {
        Self::Raster(error)
    }
}

impl From<sealwax_convert::Error> for Failure {
    fn from(error: sealwax_convert::Error) -> Self {
        Self::Convert(error)
    }
}

impl From<pdf::sign::Error> for Failure {
    fn from(error: pdf::sign::Error) -> Self {
        Self::Sign(error)
    }
}

/// The exception of a core error.
pub(crate) fn pdf_error(py: Python<'_>, error: &pdf::Error) -> PyErr {
    let message = error.to_string();
    match error {
        pdf::Error::PasswordRequired => PdfPasswordError::new_err(message),
        pdf::Error::Encrypted => PdfEncryptedError::new_err(message),
        pdf::Error::EncryptionNotKept { .. } => PdfEncryptionNotKeptError::new_err(message),
        pdf::Error::Malformed
        | pdf::Error::PagesMissing { .. }
        | pdf::Error::PageCountOutOfRange { .. }
        | pdf::Error::Io(_) => PdfReadError::new_err(message),
        pdf::Error::LimitExceeded { what } => {
            let exception = PdfLimitError::new_err(message);
            let _ = exception.value(py).setattr("limit", *what);
            exception
        }
        pdf::Error::Timeout => {
            let exception = PdfTimeoutError::new_err(message);
            let _ = exception.value(py).setattr("limit", "deadline");
            exception
        }
        pdf::Error::InvalidArgument { .. } => PyValueError::new_err(message),
        pdf::Error::FieldNameTaken => FieldNameTakenError::new_err(message),
        _ => PdfError::new_err(message),
    }
}

fn annots_error(py: Python<'_>, error: &pdf::annots::Error) -> PyErr {
    match error {
        pdf::annots::Error::Pdf(inner) => pdf_error(py, inner),
        pdf::annots::Error::Source { position, error } => {
            // The class of what went wrong with that source, its position in the message.
            let inner = annots_error(py, error);
            let message = format!("source {position}: {error}");
            let class = inner.get_type(py);
            class
                .call1((message,))
                .map(|value| {
                    if let Ok(limit) = inner.value(py).getattr("limit") {
                        let _ = value.setattr("limit", limit);
                    }
                    PyErr::from_value(value)
                })
                .unwrap_or(inner)
        }
        _ => XfdfError::new_err(error.to_string()),
    }
}

impl Failure {
    pub(crate) fn into_py_err(self, py: Python<'_>) -> PyErr {
        match self {
            Self::Pdf(error) => pdf_error(py, &error),
            Self::Annots(error) => annots_error(py, &error),
            Self::Raster(pdf::raster::Error::Pdf(error)) => pdf_error(py, &error),
            Self::Raster(pdf::raster::Error::Annots(error)) => annots_error(py, &error),
            Self::Raster(error) => PdfError::new_err(error.to_string()),
            Self::Pdfa(error) => match error {
                pdf::Error::Unsupported { .. } | pdf::Error::SaveCheck { .. } => {
                    PdfAError::new_err(error.to_string())
                }
                other => pdf_error(py, &other),
            },
            Self::Sign(error) => crate::signing::sign_error(py, error),
            Self::Convert(error) => crate::convert::convert_error(py, &error),
            Self::Value(message) => PyValueError::new_err(message),
            Self::Python(error) => error,
        }
    }
}

/// Run `work` with the interpreter detached; a panic is a `PdfError`.
pub(crate) fn run<T: Send>(
    py: Python<'_>,
    work: impl FnOnce() -> Result<T, Failure> + Send,
) -> PyResult<T> {
    match py.detach(|| catch_unwind(AssertUnwindSafe(work))) {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(failure)) => Err(failure.into_py_err(py)),
        Err(_) => Err(PdfError::new_err("internal error")),
    }
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("PdfError", py.get_type::<PdfError>())?;
    m.add("PdfReadError", py.get_type::<PdfReadError>())?;
    m.add("PdfPasswordError", py.get_type::<PdfPasswordError>())?;
    m.add("PdfEncryptedError", py.get_type::<PdfEncryptedError>())?;
    m.add(
        "PdfEncryptionNotKeptError",
        py.get_type::<PdfEncryptionNotKeptError>(),
    )?;
    m.add("PdfLimitError", py.get_type::<PdfLimitError>())?;
    m.add("PdfTimeoutError", py.get_type::<PdfTimeoutError>())?;
    m.add("XfdfError", py.get_type::<XfdfError>())?;
    m.add("PdfAError", py.get_type::<PdfAError>())?;
    m.add("FieldNameTakenError", py.get_type::<FieldNameTakenError>())?;
    Ok(())
}
