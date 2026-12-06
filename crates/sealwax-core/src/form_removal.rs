//! The interactive form taken out of a document's catalog, with the signature data only it needs:
//! the signature permissions and the validation data.

use crate::document::Document;
use crate::error::Result;
use crate::object::Object;

impl Document {
    /// Take the interactive form out of the catalog, with what only its signatures need: the
    /// form (`/AcroForm`, which holds the fields' values and `/SigFlags`), the signature
    /// permissions (`/Perms`: the certification's lock, and usage rights over a form that is
    /// gone, ISO 32000-1, 12.8.2), and the validation data (`/DSS`: the signers' certificates,
    /// OCSP responses and CRLs). The catalog is rewritten only when it has one of them to lose.
    ///
    /// When signature data goes with them (signature permissions, validation data, or a signature
    /// field that holds a signature), the document is marked redacted
    /// ([`Document::mark_redacted`]): an incremental save, which keeps the bytes the document was
    /// opened from, would keep that data. A form that cannot be read counts as signed.
    ///
    /// Flattening, taking a form's annotations out, and [`Document::clear_flattened_form`] call
    /// it.
    ///
    /// # Errors
    /// When the catalog cannot be read.
    pub fn remove_form(&mut self) -> Result<()> {
        let catalog_id = self.catalog_id();
        let Some(Object::Dict(mut catalog)) = self.object(catalog_id)? else {
            return Ok(());
        };
        let held = catalog.contains_key(b"Perms") || self.holds_signature();
        if catalog.contains_key(b"AcroForm") || catalog.contains_key(b"Perms") {
            catalog.remove(b"AcroForm");
            catalog.remove(b"Perms");
            self.set_object(catalog_id, Object::Dict(catalog));
        }
        let validated = self.remove_validation_data()?;
        if held || validated {
            self.mark_redacted();
        }
        Ok(())
    }

    /// Take the document security store (`/DSS`, the validation data of the document's
    /// signatures) out of the catalog: whether it had one.
    ///
    /// # Errors
    /// When the catalog cannot be read.
    pub fn remove_validation_data(&mut self) -> Result<bool> {
        let catalog_id = self.catalog_id();
        let Some(Object::Dict(mut catalog)) = self.object(catalog_id)? else {
            return Ok(false);
        };
        if catalog.remove(b"DSS").is_none() {
            return Ok(false);
        }
        self.set_object(catalog_id, Object::Dict(catalog));
        Ok(true)
    }

    /// Whether a signature field of the form holds a signature ([`Document::signature_fields`]);
    /// a form that cannot be read counts as one.
    fn holds_signature(&self) -> bool {
        self.signature_fields().map_or(true, |fields| {
            fields.iter().any(|field| field.signature.is_some())
        })
    }
}
