//! What comes along with the pages copied from a document, and what is left behind: a redacted copy
//! keeps what draws its pages, and nothing that may hold what was redacted.

use std::collections::HashSet;

use crate::document::Document;
use crate::error::Result;
use crate::object::{Dict, ObjId, Object};

/// How pages are copied.
#[derive(Debug, Clone, Default)]
pub(crate) struct CopyRules {
    /// The form comes along ([`Document::compose`]).
    pub(crate) keep_form: bool,
    /// A copy whose redactions another engine applied
    /// ([`Document::rebuilt_for_redaction`]): pages keep [`REDACTED_PAGE_KEYS`] alone, lose
    /// their widgets and hidden annotations, and the optional content comes along.
    pub(crate) redacted: bool,
    /// For such a copy, the forms, images and tiling patterns the pages draw: no other is copied.
    drawn: HashSet<ObjId>,
}

impl CopyRules {
    pub(crate) fn merging(keep_form: bool) -> Self {
        Self {
            keep_form,
            ..Self::default()
        }
    }

    pub(crate) fn redacted(drawn: HashSet<ObjId>) -> Self {
        Self {
            keep_form: false,
            redacted: true,
            drawn,
        }
    }

    /// Whether `object`, numbered `id` in `doc`, is a form, an image or a tiling pattern no page
    /// draws. It is told by what each has too, whatever its type says: the box of a form, the
    /// sides of an image.
    pub(crate) fn leaves_behind(&self, doc: &Document, id: ObjId, object: &Object) -> Result<bool> {
        let Object::Stream(stream) = object else {
            return Ok(false);
        };
        if !self.redacted || self.drawn.contains(&id) {
            return Ok(false);
        }
        let has = |key: &[u8]| stream.dict.contains_key(key);
        // A halftone has sides.
        if has(b"HalftoneType") {
            return Ok(false);
        }
        // A mesh may have a box.
        if (has(b"BBox") && !has(b"ShadingType"))
            || [&b"PatternType"[..], b"Width", b"Height", b"W", b"H"]
                .into_iter()
                .any(has)
        {
            return Ok(true);
        }
        let subtype = doc.resolved(stream.dict.get(b"Subtype"))?;
        let subtype = subtype.as_ref().and_then(Object::as_name);
        Ok(matches!(subtype, Some(b"Form" | b"Image")))
    }

    /// For a redacted copy, take out of `object`, read from `doc`, what nothing draws and may hold
    /// what was redacted: the data an application keeps for itself (`/PieceInfo`), the metadata,
    /// and what a form or an image stands for (`/OPI`, `/Ref`).
    pub(crate) fn take_private(&self, doc: &Document, object: &mut Object) -> Result<()> {
        if !self.redacted {
            return Ok(());
        }
        let mut pending = vec![object];
        while let Some(object) = pending.pop() {
            let dict = match object {
                Object::Array(items) => {
                    pending.extend(items.iter_mut());
                    continue;
                }
                Object::Stream(stream) => {
                    stream.dict.remove(b"Ref");
                    &mut stream.dict
                }
                Object::Dict(dict) => dict,
                _ => continue,
            };
            for key in [&b"PieceInfo"[..], b"OPI", b"Metadata"] {
                if self.is_private(doc, dict.get(key))? {
                    dict.remove(key);
                }
            }
            pending.extend(dict.iter_mut().map(|(_, value)| value));
        }
        Ok(())
    }

    /// Whether `value`, under the name of private data, is that: resources may call a font or a
    /// form so.
    fn is_private(&self, doc: &Document, value: Option<&Object>) -> Result<bool> {
        if let Some(Object::Ref(id)) = value
            && self.drawn.contains(id)
        {
            return Ok(false);
        }
        Ok(match doc.resolved(value)? {
            Some(Object::Dict(dict)) => !dict.contains_key(b"Type"),
            Some(_) => true,
            None => false,
        })
    }
}

/// The keys a page of a redacted copy keeps: what draws it, and nothing that may hold what was
/// redacted (`/PieceInfo`, `/Thumb`, `/Metadata`...).
const REDACTED_PAGE_KEYS: [&[u8]; 12] = [
    b"Type",
    b"MediaBox",
    b"CropBox",
    b"BleedBox",
    b"TrimBox",
    b"ArtBox",
    b"Rotate",
    b"UserUnit",
    b"Resources",
    b"Contents",
    b"Annots",
    b"Group",
];

/// What a redacted copy keeps of `page`.
pub(crate) fn kept_of_page(page: &Dict) -> Dict {
    let mut kept = Dict::new();
    for (key, value) in page.iter() {
        if REDACTED_PAGE_KEYS.contains(&key.as_bytes()) {
            kept.insert(key.clone(), value.clone());
        }
    }
    kept
}
