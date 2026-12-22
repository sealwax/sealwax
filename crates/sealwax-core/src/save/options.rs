//! How a document is saved in full.

use std::fmt;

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
    pub(super) protection: Protection,
}

/// How the file is encrypted.
#[derive(Debug, Clone, Default)]
pub(super) enum Protection {
    #[default]
    None,
    /// Anew, as the caller says.
    New(Encrypt),
    /// As the document came.
    Kept(Seed),
}

/// Random bytes from a secure source.
#[derive(Clone, Copy)]
pub(super) struct Seed(pub(super) [u8; 32]);

impl fmt::Debug for Seed {
    // Never shown.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Seed")
    }
}

impl SaveOptions {
    /// The cross-reference format. Default: [`XrefFormat::Stream`].
    pub fn xref(mut self, format: XrefFormat) -> Self {
        self.xref = format;
        self
    }

    /// Save encrypted ([`Encrypt`]). Default: not encrypted, whether the input was or not.
    pub fn encrypt(mut self, encrypt: Encrypt) -> Self {
        self.protection = Protection::New(encrypt);
        self
    }

    /// Save with the encryption the document came with, its passwords and what its issuer allows
    /// unchanged: a form that may be filled and not modified stays so once filled. A document that
    /// was not encrypted is saved so, and that is what a new one is, even made of the pages of an
    /// encrypted one ([`crate::Document::arrange`], [`crate::Document::rebuilt_for_redaction`]).
    /// `seed` is 32 random bytes from a secure source, others for each save, as [`Encrypt::seed`].
    /// Of this and [`SaveOptions::encrypt`], the last one called counts. Default: not encrypted,
    /// whether the input was or not.
    ///
    /// The save fails with [`crate::Error::EncryptionNotKept`] when the document asks for a
    /// password to open, even if it was opened with it, when its strings and its streams are not
    /// all encrypted alike, with RC4, AES-128 or AES-256, and when its encryption dictionary cannot
    /// be read or is in several objects.
    pub fn keep_encryption(mut self, seed: [u8; 32]) -> Self {
        self.protection = Protection::Kept(Seed(seed));
        self
    }

    /// The password the saved file opens with.
    pub(super) fn password(&self) -> &str {
        match &self.protection {
            Protection::New(encrypt) => &encrypt.user_password,
            Protection::None | Protection::Kept(_) => "",
        }
    }
}
