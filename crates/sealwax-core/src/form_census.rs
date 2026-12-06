//! What a document's interactive form holds, counted: its fields, and which of its signature
//! fields are signed. One rule says that a signature field is signed, read by the census, the
//! metadata, and the crates that verify, sign over and remove signatures.

use crate::document::Document;
use crate::error::{Error, Result};
use crate::field_tree::{FieldTree, MAX_NAME_BYTES, Met, full_name, handed_down, is_signature};
use crate::object::{Dict, ObjId, Object};

/// Interactive form facts.
#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Form {
    /// The catalog has an `/AcroForm`.
    pub acroform: bool,
    /// Terminal fields.
    pub fields: usize,
    /// `/NeedAppearances true`.
    pub need_appearances: bool,
    /// An `/XFA` entry is present.
    pub xfa: bool,
    /// Signature fields that hold a signature: their value, or the one a parent hands down to
    /// them, is a signature dictionary.
    pub signed_signature_fields: usize,
    /// Signature fields left empty.
    pub empty_signature_fields: usize,
}

/// A signature field of the form, and the signature it holds.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct SignatureField {
    /// Its full name: the partial names (`/T`) from the top of the form down, joined by dots.
    pub name: String,
    /// Its object, when it is one of its own.
    pub id: Option<ObjId>,
    /// The signature dictionary it holds: its value, or the one a parent hands down to it, when
    /// that is a dictionary; `None` for a field left empty.
    pub signature: Option<Dict>,
    /// The object of that signature dictionary, when it is one of its own.
    pub signature_id: Option<ObjId>,
    /// Its kids that are widgets, as [`crate::FieldNode::widgets`]. A field merged with its
    /// widget is its own [`SignatureField::id`].
    pub widgets: Vec<ObjId>,
}

impl Document {
    /// The signature fields of the form (`/FT /Sig`, their own or handed down) that are
    /// terminal: none of their kids is a field, with a partial name (`/T`), a type (`/FT`) or
    /// kids (`/Kids`) of its own, met for the first time. Each comes with the signature it holds: its value
    /// (`/V`), or the one a parent hands down to it, when that is a dictionary. A value of its
    /// own, of any kind, replaces the one a parent hands down. The field tree is read as the
    /// document stands, changes made to it included, each object once.
    ///
    /// This is the rule sealwax reads wherever a signature field counts as signed: the census,
    /// the metadata, verifying and removing signatures, refusing a certification over a
    /// signature.
    ///
    /// # Errors
    /// [`crate::Error::LimitExceeded`] for a field tree deeper than 32 levels, of more than
    /// 100,000 nodes, or whose names take more than 16 MiB, and for an object sealwax cannot
    /// read: a signature field is never left out unsaid. [`crate::Error::Timeout`] past the
    /// document's deadline.
    pub fn signature_fields(&self) -> Result<Vec<SignatureField>> {
        let FieldTree { nodes, met } = self.field_tree()?;
        let mut found = Vec::new();
        let mut name_bytes = 0usize;
        for met in met {
            self.check_time()?;
            let index = match met {
                Met::Field(index) => index,
                Met::Unread(error) => return Err(error),
            };
            if !is_signature(&nodes, index) {
                continue;
            }
            let name = full_name(&nodes, index);
            name_bytes = name_bytes.saturating_add(name.len());
            if name_bytes > MAX_NAME_BYTES {
                return Err(Error::LimitExceeded {
                    what: "field_names",
                });
            }
            let value = handed_down(&nodes, index, |node| node.value.as_ref());
            let signature = self.resolved_dict(value)?;
            let signature_id = value
                .and_then(Object::as_ref_id)
                .filter(|_| signature.is_some());
            let node = nodes.get(index);
            found.push(SignatureField {
                name,
                id: node.and_then(|node| node.id),
                signature,
                signature_id,
                widgets: node.map(|node| node.widgets.clone()).unwrap_or_default(),
            });
        }
        Ok(found)
    }

    /// What the form holds, counted on the document as it stands: what cannot be read is left
    /// out, the rest is counted, whatever the deadline.
    pub(crate) fn form_facts(&self) -> Form {
        let Ok(Some(acroform)) = self.acroform() else {
            return Form::default();
        };
        let need_appearances = self.resolved(acroform.get(b"NeedAppearances"));
        let mut form = Form {
            acroform: true,
            need_appearances: matches!(need_appearances, Ok(Some(Object::Bool(true)))),
            xfa: acroform.contains_key(b"XFA"),
            ..Form::default()
        };
        let Ok(FieldTree { nodes, met }) = self.field_tree() else {
            return form;
        };
        for met in met {
            let Met::Field(index) = met else {
                continue;
            };
            form.fields += 1;
            if !is_signature(&nodes, index) {
                continue;
            }
            let value = handed_down(&nodes, index, |node| node.value.as_ref());
            match self.resolved_dict(value) {
                Ok(Some(_)) => form.signed_signature_fields += 1,
                _ => form.empty_signature_fields += 1,
            }
        }
        form
    }
}
