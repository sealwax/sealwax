//! What a document's interactive form holds, counted: its fields, and which of its signature
//! fields are signed.

use std::collections::BTreeSet;

use hayro_syntax::object::{Array, Dict};

use crate::census::{MAX_DEPTH, name};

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

impl Form {
    /// Count a terminal field of type `field_type`: a signature field holds a signature when
    /// its value, or the one a parent hands down to it, is a signature dictionary.
    fn count(&mut self, field_type: Option<&str>, signature: bool) {
        self.fields += 1;
        if field_type == Some("Sig") {
            if signature {
                self.signed_signature_fields += 1;
            } else {
                self.empty_signature_fields += 1;
            }
        }
    }
}

/// A field to visit: the type and the signature its parents hand down to it, and its depth.
type Pending<'a> = (Dict<'a>, Option<String>, bool, usize);

pub(crate) fn form(acroform: &Dict<'_>) -> Form {
    let mut form = Form {
        acroform: true,
        need_appearances: acroform.get::<bool>(b"NeedAppearances").unwrap_or(false),
        xfa: acroform.contains_key(b"XFA"),
        ..Form::default()
    };
    if let Some(fields) = acroform.get::<Array<'_>>(b"Fields") {
        let mut stack: Vec<Pending<'_>> = fields
            .iter::<Dict<'_>>()
            .map(|f| (f, None, false, 0))
            .collect();
        let mut seen = BTreeSet::new();
        while let Some((field, inherited_type, inherited_signature, depth)) = stack.pop() {
            if let Some(id) = field.obj_id()
                && !seen.insert(id)
            {
                continue;
            }
            let field_type = name(&field, b"FT").or(inherited_type);
            // A value of its own replaces the one a parent hands down.
            let own = field
                .contains_key(b"V")
                .then(|| field.get::<Dict<'_>>(b"V").is_some());
            let signature = own.unwrap_or(inherited_signature);
            let kids: Vec<Dict<'_>> = field
                .get::<Array<'_>>(b"Kids")
                .map(|k| {
                    k.iter::<Dict<'_>>()
                        .filter(|kid| kid.contains_key(b"T") || kid.contains_key(b"FT"))
                        .collect()
                })
                .unwrap_or_default();
            if kids.is_empty() || depth >= MAX_DEPTH {
                form.count(field_type.as_deref(), signature);
            } else {
                stack.extend(
                    kids.into_iter()
                        .map(|kid| (kid, field_type.clone(), signature, depth + 1)),
                );
            }
        }
    }
    form
}
