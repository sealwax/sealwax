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
    /// the files attached to it (`/AF`, `/MCAF`), and what a form or an image stands for (`/OPI`, `/Ref`).
    ///
    /// `object` holds resources, under their names, when `are_names`: those it refers to are added
    /// to `names`.
    pub(crate) fn take_private(
        &self,
        doc: &Document,
        object: &mut Object,
        are_names: bool,
        names: &mut HashSet<ObjId>,
    ) -> Result<()> {
        if !self.redacted {
            return Ok(());
        }
        let mut pending = vec![(object, are_names)];
        while let Some((object, are_names)) = pending.pop() {
            let dict = match object {
                Object::Array(items) => {
                    pending.extend(items.iter_mut().map(|item| (item, false)));
                    continue;
                }
                Object::Stream(stream) => {
                    stream.dict.remove(b"Ref");
                    &mut stream.dict
                }
                Object::Dict(dict) => dict,
                _ => continue,
            };
            // That of a pattern is under the name of those of resources.
            if !are_names || dict.contains_key(b"ShadingType") {
                for key in PRIVATE {
                    if self.is_private(doc, key, dict.get(key))? {
                        dict.remove(key);
                    }
                }
            }
            for (key, value) in dict.iter_mut() {
                let are_names = RESOURCES.contains(&key.as_bytes());
                if let Object::Ref(id) = value
                    && are_names
                {
                    names.insert(*id);
                }
                pending.push((value, are_names));
            }
        }
        Ok(())
    }

    /// Whether `value`, under the name of private data, is that: resources may call what is drawn
    /// so.
    fn is_private(&self, doc: &Document, key: &[u8], value: Option<&Object>) -> Result<bool> {
        if let Some(Object::Ref(id)) = value
            && self.drawn.contains(id)
        {
            return Ok(false);
        }
        let kinds: [&[u8]; 4] = [b"Type", b"Subtype", b"ShadingType", b"PatternType"];
        Ok(match doc.resolved(value)? {
            // A file, or several.
            Some(Object::Dict(file)) if key.ends_with(b"AF") && file.contains_key(b"EF") => true,
            Some(Object::Dict(dict)) => !kinds.iter().any(|kind| dict.contains_key(kind)),
            Some(Object::Stream(stream)) => !stream.dict.contains_key(b"ShadingType"),
            // A colour space starts with its name.
            Some(Object::Array(items)) => !matches!(items.first(), Some(Object::Name(_))),
            Some(Object::Name(_)) | None => false,
            Some(_) => true,
        })
    }
}

/// The keys of what nothing draws; the last two, of the files of an object and of marked content.
const PRIVATE: [&[u8]; 5] = [b"PieceInfo", b"OPI", b"Metadata", b"AF", b"MCAF"];

/// The entries of resources: the keys of what they hold are names.
const RESOURCES: [&[u8]; 7] = [
    b"ColorSpace",
    b"ExtGState",
    b"Font",
    b"Pattern",
    b"Properties",
    b"Shading",
    b"XObject",
];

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
