//! What a document's interactive form holds, counted: its fields, and which of its signature
//! fields are signed. One rule says that a signature field is signed, read by the census, the
//! metadata, and the crates that verify, sign over and remove signatures.

use std::collections::HashSet;

use crate::census::MAX_DEPTH;
use crate::document::Document;
use crate::error::Result;
use crate::object::{Dict, ObjId, Object};
use crate::text::decode_text_string;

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
}

/// A terminal field of the form: its full name, its object, and the type and the value it holds
/// or a parent hands down to it.
struct TerminalField {
    name: String,
    id: Option<ObjId>,
    field_type: Option<Vec<u8>>,
    value: Option<Object>,
}

/// A node of the field tree to visit: what its parents hand down to it, and its depth.
struct Pending {
    node: Object,
    name: String,
    field_type: Option<Vec<u8>>,
    value: Option<Object>,
    depth: usize,
}

impl Document {
    /// The signature fields of the form (`/FT /Sig`, their own or handed down) that are
    /// terminal: none of their kids has a partial name (`/T`) or a type (`/FT`) of its own. Each
    /// comes with the signature it holds: its value (`/V`), or the one a parent hands down to it,
    /// when that is a dictionary. A value of its own, of any kind, replaces the one a parent
    /// hands down. The field tree is read as the document stands, changes made to it included;
    /// 16 levels deep, each object once.
    ///
    /// This is the rule sealwax reads wherever a signature field counts as signed: the census,
    /// the metadata, verifying and removing signatures, refusing a certification over a
    /// signature.
    ///
    /// # Errors
    /// [`crate::Error::Timeout`] past the document's deadline, or an object sealwax cannot read.
    pub fn signature_fields(&self) -> Result<Vec<SignatureField>> {
        let fields = self.terminal_fields()?;
        self.signatures_of(fields)
    }

    /// What the form holds, counted on the document as it stands; a form that cannot be read
    /// whole counts no fields.
    pub(crate) fn form_facts(&self) -> Form {
        let Ok(Some(acroform)) = self.acroform() else {
            return Form::default();
        };
        let mut form = Form {
            acroform: true,
            need_appearances: matches!(acroform.get(b"NeedAppearances"), Some(Object::Bool(true))),
            xfa: acroform.contains_key(b"XFA"),
            ..Form::default()
        };
        let Ok(fields) = self.terminal_fields() else {
            return form;
        };
        form.fields = fields.len();
        let Ok(signatures) = self.signatures_of(fields) else {
            return form;
        };
        form.signed_signature_fields = signatures.iter().filter(|f| f.signature.is_some()).count();
        form.empty_signature_fields = signatures.len() - form.signed_signature_fields;
        form
    }

    /// The signature fields among `fields`, each with the signature it holds.
    fn signatures_of(&self, fields: Vec<TerminalField>) -> Result<Vec<SignatureField>> {
        let mut found = Vec::new();
        for field in fields {
            if field.field_type.as_deref() != Some(b"Sig") {
                continue;
            }
            let signature = self.resolved_dict(field.value.as_ref())?;
            let signature_id = field
                .value
                .as_ref()
                .and_then(Object::as_ref_id)
                .filter(|_| signature.is_some());
            found.push(SignatureField {
                name: field.name,
                id: field.id,
                signature,
                signature_id,
            });
        }
        Ok(found)
    }

    /// The terminal fields of the form, each with its full name and the type and the value it
    /// holds or a parent hands down to it.
    fn terminal_fields(&self) -> Result<Vec<TerminalField>> {
        let Some(acroform) = self.acroform()? else {
            return Ok(Vec::new());
        };
        let Some(Object::Array(top)) = self.resolved(acroform.get(b"Fields"))? else {
            return Ok(Vec::new());
        };
        let mut stack: Vec<Pending> = top.into_iter().map(Pending::top).collect();
        let mut seen = HashSet::new();
        let mut found = Vec::new();
        while let Some(pending) = stack.pop() {
            self.check_time()?;
            let id = pending.node.as_ref_id();
            if id.is_some_and(|id| !seen.insert(id)) {
                continue;
            }
            let Some(node) = self.resolved_dict(Some(&pending.node))? else {
                continue;
            };
            let field = TerminalField {
                name: full_name(&pending.name, &node),
                id,
                field_type: node
                    .get(b"FT")
                    .and_then(Object::as_name)
                    .map(<[u8]>::to_vec),
                // A value of its own, of any kind, replaces the one a parent hands down.
                value: node.get(b"V").cloned(),
            }
            .handed(pending.field_type, pending.value);
            let kids = self.field_kids(&node)?;
            if kids.is_empty() || pending.depth >= MAX_DEPTH {
                found.push(field);
            } else {
                stack.extend(
                    kids.into_iter()
                        .map(|kid| field.pending(kid, pending.depth + 1)),
                );
            }
        }
        Ok(found)
    }

    /// The kids of the field tree node `node` that are fields: a partial name (`/T`) or a type
    /// (`/FT`) of their own; its widgets are not.
    fn field_kids(&self, node: &Dict) -> Result<Vec<Object>> {
        let Some(Object::Array(kids)) = self.resolved(node.get(b"Kids"))? else {
            return Ok(Vec::new());
        };
        let mut fields = Vec::new();
        for kid in kids {
            if let Some(dict) = self.resolved_dict(Some(&kid))?
                && (dict.contains_key(b"T") || dict.contains_key(b"FT"))
            {
                fields.push(kid);
            }
        }
        Ok(fields)
    }

    /// The form of the document (`/AcroForm` of the catalog), when it is a dictionary.
    fn acroform(&self) -> Result<Option<Dict>> {
        let Some(Object::Dict(catalog)) = self.object(self.catalog_id())? else {
            return Ok(None);
        };
        self.resolved_dict(catalog.get(b"AcroForm"))
    }
}

impl TerminalField {
    /// The field with the type and the value a parent hands down, where it has none of its own.
    fn handed(mut self, field_type: Option<Vec<u8>>, value: Option<Object>) -> Self {
        self.field_type = self.field_type.or(field_type);
        self.value = self.value.or(value);
        self
    }

    /// Its kid `node` at `depth`, to visit with what the field hands down.
    fn pending(&self, node: Object, depth: usize) -> Pending {
        Pending {
            node,
            name: self.name.clone(),
            field_type: self.field_type.clone(),
            value: self.value.clone(),
            depth,
        }
    }
}

impl Pending {
    /// A field of the form's `/Fields`, nothing handed down to it.
    fn top(node: Object) -> Self {
        Self {
            node,
            name: String::new(),
            field_type: None,
            value: None,
            depth: 0,
        }
    }
}

/// The full name of `node` under the parent named `parent`: its partial name (`/T`) after a dot,
/// or the parent's name when it has none.
fn full_name(parent: &str, node: &Dict) -> String {
    let Some(Object::String(partial)) = node.get(b"T") else {
        return parent.to_owned();
    };
    let partial = decode_text_string(partial);
    if parent.is_empty() {
        partial
    } else {
        format!("{parent}.{partial}")
    }
}
