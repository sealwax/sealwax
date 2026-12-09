//! What comes along with the pages copied from a document, and what is left behind: a redacted copy
//! keeps what draws its pages, and nothing that may hold what was redacted.

use std::collections::HashMap;

use crate::document::Document;
use crate::error::Result;
use crate::limits::{Drawn, GLYPHS};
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
    /// For such a copy, what the pages draw and name: no other form, image, tiling pattern or
    /// resource is copied.
    drawn: Drawn,
}

impl CopyRules {
    pub(crate) fn merging(keep_form: bool) -> Self {
        Self {
            keep_form,
            ..Self::default()
        }
    }

    pub(crate) fn redacted(drawn: Drawn) -> Self {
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
        if !self.redacted || self.drawn.has(id) {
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
    /// the files and sounds attached, what a form or an image stands for (`/OPI`, `/Ref`), and the
    /// resources no content names.
    ///
    /// `object` is written in one of `holders`, and is there for what `roles` say of the first.
    pub(crate) fn take_private(
        &self,
        doc: &Document,
        object: &mut Object,
        holders: &[ObjId],
        roles: &mut Roles,
    ) -> Result<()> {
        let role = holders.first().map_or(Role::Other, |id| roles.of(*id));
        self.take_private_as(doc, object, role, holders, roles)
    }

    /// As [`CopyRules::take_private`], for the resources of a page.
    pub(crate) fn take_private_of_resources(
        &self,
        doc: &Document,
        resources: &mut Object,
        holders: &[ObjId],
        roles: &mut Roles,
    ) -> Result<()> {
        self.take_private_as(doc, resources, Role::Resources, holders, roles)
    }

    fn take_private_as(
        &self,
        doc: &Document,
        object: &mut Object,
        role: Role,
        holders: &[ObjId],
        roles: &mut Roles,
    ) -> Result<()> {
        if !self.redacted {
            return Ok(());
        }
        let mut pending = vec![(object, role)];
        while let Some((object, role)) = pending.pop() {
            let (dict, role) = match object {
                Object::Array(items) => {
                    pending.extend(items.iter_mut().map(|item| (item, Role::Other)));
                    continue;
                }
                Object::Stream(stream) => {
                    stream.dict.remove(b"Ref");
                    (&mut stream.dict, Role::Other)
                }
                Object::Dict(dict) => (dict, role),
                Object::Ref(id) => {
                    roles.set(*id, role);
                    continue;
                }
                _ => continue,
            };
            match role {
                Role::Other => {
                    let mut failed = None;
                    dict.retain(|key, value| {
                        let key = key.as_bytes();
                        let is_private = PRIVATE.contains(&key)
                            && self
                                .is_private(doc, key, Some(value))
                                .unwrap_or_else(|error| {
                                    failed = Some(error);
                                    true
                                });
                        !is_private
                    });
                    if let Some(error) = failed {
                        return Err(error);
                    }
                }
                Role::Resources => {
                    dict.retain(|key, _| {
                        key.as_bytes() == b"ProcSet" || entry(key.as_bytes()).is_some()
                    });
                }
                Role::Names(entry) => dict.retain(|name, _| {
                    let name = name.as_bytes();
                    (entry == b"ColorSpace" && name.starts_with(b"Default"))
                        || holders.iter().any(|id| self.drawn.uses(*id, entry, name))
                }),
            }
            for (key, value) in dict.iter_mut() {
                let role = match (role, key.as_bytes()) {
                    (Role::Other, b"Resources") => Role::Resources,
                    // Only a Type 3 font has any use for them, however it says it is one.
                    (Role::Other, GLYPHS) => Role::Names(GLYPHS),
                    (Role::Resources, key) => entry(key).map_or(Role::Other, Role::Names),
                    _ => Role::Other,
                };
                pending.push((value, role));
            }
        }
        Ok(())
    }

    /// Whether `value`, under the name of private data, is that: resources may call what is drawn
    /// so.
    fn is_private(&self, doc: &Document, key: &[u8], value: Option<&Object>) -> Result<bool> {
        if let Some(Object::Ref(id)) = value
            && self.drawn.has(*id)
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

/// What an object of the copied document is there for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Role {
    Other,
    /// It holds what an entry of resources names, or the glyphs of a font.
    Names(&'static [u8]),
    Resources,
}

/// The roles of the objects known so far, others than [`Role::Other`].
#[derive(Debug, Default)]
pub(crate) struct Roles {
    known: HashMap<ObjId, Role>,
    /// Those whose role changed, to copy again if they were.
    changed: Vec<ObjId>,
    /// The parent of each node of the page tree met: one with many kids is long to read.
    parents: HashMap<ObjId, Option<ObjId>>,
}

/// How far up a page may inherit its resources from.
const MAX_TREE_DEPTH: usize = 64;

impl Roles {
    fn of(&self, id: ObjId) -> Role {
        self.known.get(&id).copied().unwrap_or(Role::Other)
    }

    fn set(&mut self, id: ObjId, role: Role) {
        if role > self.of(id) {
            self.known.insert(id, role);
            self.changed.push(id);
        }
    }

    /// Where what `page`, numbered `id`, draws with may be written: in it, or in what it inherits
    /// its resources from.
    pub(crate) fn holders(&mut self, doc: &Document, id: ObjId, page: &Dict) -> Result<Vec<ObjId>> {
        let mut holders = vec![id];
        // Where a page is written in the page tree, what is written in it is there too.
        let within = doc.holder_of_page(id);
        if page.contains_key(b"Resources") {
            holders.extend(within);
            return Ok(holders);
        }
        let mut parent = page.get(b"Parent").and_then(Object::as_ref_id).or(within);
        while let Some(node) = parent
            && holders.len() < MAX_TREE_DEPTH
            && !holders.contains(&node)
        {
            holders.push(node);
            parent = match self.parents.get(&node) {
                Some(known) => *known,
                None => {
                    let dict = doc.object(node)?;
                    let dict = dict.as_ref().and_then(Object::as_dict);
                    let above = dict.and_then(|dict| dict.get(b"Parent")?.as_ref_id());
                    self.parents.insert(node, above);
                    above
                }
            };
        }
        Ok(holders)
    }

    pub(crate) fn take_changed(&mut self) -> Vec<ObjId> {
        std::mem::take(&mut self.changed)
    }
}

/// The entry of resources `key` is, if it is one that holds names.
fn entry(key: &[u8]) -> Option<&'static [u8]> {
    RESOURCES.into_iter().find(|entry| *entry == key)
}

/// The keys of what nothing draws: data of applications, the files of an object, of marked content
/// and of an annotation, the sound of one.
const PRIVATE: [&[u8]; 8] = [
    b"PieceInfo",
    b"OPI",
    b"Metadata",
    b"AF",
    b"MCAF",
    b"EF",
    b"RF",
    b"Sound",
];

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
