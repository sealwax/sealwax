//! How a document is saved in full.

use crate::encrypt::Encrypt;

/// How a full save writes its cross-reference information.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum XrefFormat {
    /// A compressed cross-reference stream, every object that is not a stream packed into
    /// compressed object streams (PDF 1.5, allowed by PDF/A-2 and PDF/A-3). An encrypted save
    /// leaves the catalog out of them.
    #[default]
    Stream,
    /// A classic cross-reference table and no object stream: readable by every PDF reader.
    Table,
}

/// How to save a document in full.
#[derive(Debug, Clone, Default)]
pub struct SaveOptions {
    pub(super) xref: XrefFormat,
    pub(super) encrypt: Option<Encrypt>,
}

impl SaveOptions {
    /// The cross-reference format. Default: [`XrefFormat::Stream`].
    pub fn xref(mut self, format: XrefFormat) -> Self {
        self.xref = format;
        self
    }

    /// Save encrypted ([`Encrypt`]). Default: not encrypted, whether the input was or not.
    pub fn encrypt(mut self, encrypt: Encrypt) -> Self {
        self.encrypt = Some(encrypt);
        self
    }
}
