//! The interactive form taken out of a document's catalog, with the signature data only it gave a
//! place to: the signature permissions and the validation data.

use crate::document::Document;
use crate::error::{Error, Result};
use crate::object::{ObjId, Object};

/// The signatures the form's fields hold, as [`Document::signature_fields`] reads them.
struct Held {
    /// Whether a field holds one.
    any: bool,
    /// Those that are objects of their own.
    values: Vec<ObjId>,
}

impl Document {
    /// Take the interactive form (`/AcroForm`, which holds the fields' values and `/SigFlags`) out
    /// of the catalog, with the signature data only it gave a place to: the signature permissions
    /// (`/Perms`, ISO 32000-1, 12.8.4: the certification's lock, and usage rights over a form that
    /// is gone) and the validation data (`/DSS`: the signers' certificates, OCSP responses and
    /// CRLs). The signature dictionaries the fields held are written over with null, for anything
    /// that still names a field (a form action). The caller takes the widgets out of the pages:
    /// flattening paints them first.
    ///
    /// When signature data goes (a field that holds a signature, a certification's lock, or
    /// validation data), the document is marked redacted ([`Document::mark_redacted`]): an
    /// incremental save, which keeps the bytes the document was opened from, would keep it. A
    /// form that cannot be read counts as signed. Usage rights alone (`/Perms /UR3`), which hold
    /// the issuing application's certificate and no signer's, do not.
    ///
    /// Flattening, taking a form's annotations out, and [`Document::clear_flattened_form`] call
    /// it.
    ///
    /// # Errors
    /// [`Error::Timeout`] past the document's deadline; when the catalog cannot be read.
    pub fn remove_form(&mut self) -> Result<()> {
        let catalog_id = self.catalog_id();
        let Some(Object::Dict(mut catalog)) = self.object(catalog_id)? else {
            return Ok(());
        };
        let certified = self
            .resolved_dict(catalog.get(b"Perms"))?
            .is_some_and(|perms| perms.contains_key(b"DocMDP"));
        let held = self.held_signatures()?;
        // The catalog is rewritten only when it has something to lose: on a damaged file, the
        // one read now can differ from the one the pages were found from.
        if catalog.contains_key(b"AcroForm") || catalog.contains_key(b"Perms") {
            catalog.remove(b"AcroForm");
            catalog.remove(b"Perms");
            self.set_object(catalog_id, Object::Dict(catalog));
        }
        let validated = self.remove_validation_data()?;
        let signed = held.as_ref().is_none_or(|held| held.any);
        for &value in held.iter().flat_map(|held| &held.values) {
            self.set_object(value, Object::Null);
        }
        if signed || certified || validated {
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

    /// The signatures the form's fields hold; `None` for a form that cannot be read, which counts
    /// as signed.
    fn held_signatures(&self) -> Result<Option<Held>> {
        match self.signature_fields() {
            Ok(fields) => Ok(Some(Held {
                any: fields.iter().any(|field| field.signature.is_some()),
                values: fields
                    .iter()
                    .filter_map(|field| field.signature_id)
                    .collect(),
            })),
            Err(Error::Timeout) => Err(Error::Timeout),
            Err(_) => Ok(None),
        }
    }
}
