//! The package's error classes (`js/errors.js`), made from the errors of the Rust code.

use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/js/errors.js")]
extern "C" {
    #[wasm_bindgen(js_name = makeError)]
    pub(crate) fn make_error(kind: &str, message: &str, limit: Option<String>) -> JsValue;
}

/// The JavaScript error of a core error.
pub(crate) fn core_error(error: &sealwax_core::Error) -> JsValue {
    use sealwax_core::Error;
    let message = error.to_string();
    match error {
        Error::PasswordRequired => make_error("password", &message, None),
        Error::Encrypted => make_error("encrypted", &message, None),
        Error::EncryptionNotKept { .. } => make_error("kept", &message, None),
        Error::Malformed
        | Error::PagesMissing { .. }
        | Error::PageCountOutOfRange { .. }
        | Error::Io(_) => make_error("read", &message, None),
        Error::LimitExceeded { what } => make_error("limit", &message, Some((*what).to_owned())),
        Error::Timeout => make_error("timeout", &message, Some("deadline".to_owned())),
        Error::InvalidArgument { .. } => make_error("argument", &message, None),
        Error::FieldNameTaken => make_error("name", &message, None),
        _ => make_error("pdf", &message, None),
    }
}

/// The JavaScript error of an annotation error.
pub(crate) fn annots_error(error: &sealwax_annots::Error) -> JsValue {
    use sealwax_annots::Error;
    match error {
        Error::Pdf(inner) => core_error(inner),
        Error::Source { error: inner, .. } => {
            let kind = match inner.as_ref() {
                Error::Pdf(sealwax_core::Error::PasswordRequired) => "password",
                Error::Pdf(sealwax_core::Error::Encrypted) => "encrypted",
                Error::Pdf(
                    sealwax_core::Error::Malformed
                    | sealwax_core::Error::PagesMissing { .. }
                    | sealwax_core::Error::PageCountOutOfRange { .. }
                    | sealwax_core::Error::Io(_),
                ) => "read",
                Error::Pdf(sealwax_core::Error::LimitExceeded { .. }) => "limit",
                Error::Pdf(sealwax_core::Error::Timeout) => "timeout",
                Error::Pdf(_) => "pdf",
                _ => "xfdf",
            };
            let limit = match inner.as_ref() {
                Error::Pdf(sealwax_core::Error::LimitExceeded { what }) => Some((*what).to_owned()),
                Error::Pdf(sealwax_core::Error::Timeout) => Some("deadline".to_owned()),
                _ => None,
            };
            make_error(kind, &error.to_string(), limit)
        }
        _ => make_error("xfdf", &error.to_string(), None),
    }
}

/// The JavaScript error of a rendering error.
pub(crate) fn raster_error(error: &sealwax_raster::Error) -> JsValue {
    match error {
        sealwax_raster::Error::Pdf(inner) => core_error(inner),
        sealwax_raster::Error::Annots(inner) => annots_error(inner),
        other => make_error("pdf", &other.to_string(), None),
    }
}

pub(crate) fn argument(message: &str) -> JsValue {
    make_error("argument", message, None)
}
