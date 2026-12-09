//! What a full save changes in the pages, so that each reads back as it was read.

use std::collections::{HashMap, HashSet};

use crate::document::SharedResources;
use crate::error::{Error, Result};
use crate::object::{Dict, Name, ObjId, Object};
use crate::save::Source;

/// What a full save changes in the pages, so that each reads back as hayro read it:
/// - every page carries what it inherited (`/MediaBox`, `/CropBox`, `/Rotate`, `/Resources`), as
///   qpdf does. A damaged file can resolve the same parent differently from one read to the
///   next (a repaired cross-reference, hayro issue #1746); the page no longer depends on it;
/// - when the catalog's `/Pages` does not lead to a page tree, hayro still finds the page
///   objects by scanning the file. Written as is, the output would have no page at all: a new
///   page tree lists the pages found.
#[expect(clippy::too_many_lines)]
pub(super) fn page_patches(source: &Source<'_>) -> Result<HashMap<ObjId, Object>> {
    let doc = source.doc;
    let mut patches = HashMap::new();
    let geometry = doc.geometry();
    let inherited = doc.inherited_resources()?;
    let page_ids = doc.page_ids();
    let catalog_id = doc.catalog_id();
    // A catalog that is no dictionary (a stream a later revision gave its number, in a fuzzed
    // file) leads to no page, though hayro found them: a catalog of its own is written, over the
    // tree rebuilt, and what the object held is not kept.
    let mut catalog = match source.load(catalog_id)? {
        Some(Object::Dict(catalog)) => catalog,
        _ => {
            let mut catalog = Dict::new();
            catalog.insert("Type", Name::from("Catalog"));
            catalog
        }
    };
    // The tree is kept only when walking it gives back the pages hayro found, in the same order.
    let found: Vec<Option<ObjId>> = match catalog.get(b"Pages").and_then(Object::as_ref_id) {
        Some(root) => tree_leaves(source, root, page_ids.len())?
            .into_iter()
            .map(Some)
            .collect(),
        None => Vec::new(),
    };
    let rebuild = found != page_ids && !page_ids.is_empty() && page_ids.iter().all(Option::is_some);
    let tree_id = if rebuild {
        Some(ObjId::new(doc.next_free_number()?))
    } else {
        None
    };

    let mut last_new = tree_id;
    let mut shared = SharedResources::new(inherited.iter().flatten());

    let rect = |r: crate::geometry::Rect| -> Object {
        vec![r.x1.into(), r.y1.into(), r.x2.into(), r.y2.into()].into()
    };
    for ((id, geometry), resources) in page_ids.iter().zip(&geometry).zip(inherited) {
        let Some(id) = id else {
            continue;
        };
        let Some(Object::Dict(mut page)) = source.load(*id)? else {
            continue;
        };
        doc.check_time()?;
        let resources = match resources {
            Some(resources) if !page.contains_key(b"Resources") => {
                let own = shared.object(&resources, |resources| {
                    let id = ObjId::new(match last_new {
                        Some(last) => doc.free_number_from(last.number.saturating_add(1))?,
                        None => doc.next_free_number()?,
                    });
                    if tree_id == Some(id) || patches.contains_key(&id) {
                        return Err(Error::LimitExceeded {
                            what: "object numbers",
                        });
                    }
                    last_new = Some(id);
                    patches.insert(id, resources.clone());
                    Ok(id)
                })?;
                Some(own.map_or_else(|| (*resources).clone(), Object::Ref))
            }
            _ => None,
        };
        let mut changed = false;
        // A page the caller changed keeps what the caller set; what it inherited and does not
        // set itself is pushed onto it, like on every page. For the others, the dictionary read
        // now can differ from the one measured (a repaired cross-reference): what the document
        // reported wins.
        if doc.overlay().contains_key(id) {
            let degrees = i64::from(geometry.rotation.degrees());
            let inherited: [(&str, Option<Object>); 4] = [
                ("Resources", resources),
                ("MediaBox", Some(rect(geometry.media_box))),
                (
                    "CropBox",
                    (geometry.crop_box != geometry.media_box).then(|| rect(geometry.crop_box)),
                ),
                ("Rotate", (degrees != 0).then_some(Object::Integer(degrees))),
            ];
            for (key, value) in inherited {
                if let Some(value) = value
                    && !page.contains_key(key.as_bytes())
                {
                    page.insert(key, value);
                    changed = true;
                }
            }
            if let Some(tree_id) = tree_id {
                page.insert("Type", Name::from("Page"));
                page.insert("Parent", tree_id);
                changed = true;
            }
            if changed {
                patches.insert(*id, Object::Dict(page));
            }
            continue;
        }
        if page.get(b"MediaBox").and_then(as_rect) != Some(geometry.media_box) {
            page.insert("MediaBox", rect(geometry.media_box));
            changed = true;
        }
        let crop_reads_back = match page.get(b"CropBox").and_then(as_rect) {
            Some(own) => {
                let clipped = own.intersect(&geometry.media_box);
                let visible = clipped.width() > 0.0 && clipped.height() > 0.0;
                (if visible { clipped } else { geometry.media_box }) == geometry.crop_box
            }
            None => geometry.crop_box == geometry.media_box,
        };
        if !crop_reads_back {
            page.insert("CropBox", rect(geometry.crop_box));
            changed = true;
        }
        let degrees = geometry.rotation.degrees();
        let own_degrees = page
            .get(b"Rotate")
            .and_then(Object::as_i64)
            .map_or(0, |r| r.rem_euclid(360));
        if own_degrees != i64::from(degrees) {
            page.insert("Rotate", i64::from(degrees));
            changed = true;
        }
        if let Some(resources) = resources {
            page.insert("Resources", resources);
            changed = true;
        }
        if let Some(tree_id) = tree_id {
            page.insert("Type", Name::from("Page"));
            page.insert("Parent", tree_id);
            changed = true;
        }
        if changed {
            patches.insert(*id, Object::Dict(page));
        }
    }

    if let Some(tree_id) = tree_id {
        let mut tree = Dict::new();
        tree.insert("Type", Name::from("Pages"));
        tree.insert(
            "Kids",
            page_ids
                .iter()
                .flatten()
                .map(|id| Object::Ref(*id))
                .collect::<Vec<_>>(),
        );
        tree.insert("Count", i64::try_from(page_ids.len()).unwrap_or(i64::MAX));
        patches.insert(tree_id, Object::Dict(tree));
        catalog.insert("Pages", tree_id);
        patches.insert(catalog_id, Object::Dict(catalog));
    }
    Ok(patches)
}

/// The leaves of the page tree under `root`, in document order: what a reader would take as
/// the pages. Stops once past `expected` leaves.
fn tree_leaves(source: &Source<'_>, root: ObjId, expected: usize) -> Result<Vec<ObjId>> {
    const MAX_DEPTH: usize = 64;
    let mut leaves = Vec::new();
    let mut seen = HashSet::new();
    let mut stack = vec![(root, 0)];
    while let Some((id, depth)) = stack.pop() {
        if depth > MAX_DEPTH || !seen.insert(id) {
            continue;
        }
        let Some(object) = source.load(id)? else {
            continue;
        };
        let Some(dict) = object.as_dict() else {
            continue;
        };
        match dict.get(b"Kids").and_then(Object::as_array) {
            Some(kids) => stack.extend(
                kids.iter()
                    .rev()
                    .filter_map(Object::as_ref_id)
                    .map(|kid| (kid, depth + 1)),
            ),
            None => {
                leaves.push(id);
                if leaves.len() > expected {
                    break;
                }
            }
        }
    }
    Ok(leaves)
}

/// A rectangle as the geometry reads it: normalized, and at the `f32` precision hayro-syntax
/// reads rectangles with.
#[allow(clippy::cast_possible_truncation)]
fn as_rect(object: &Object) -> Option<crate::geometry::Rect> {
    let value = |item: &Object| item.as_f64().map(|v| f64::from(v as f32));
    match object.as_array()? {
        [a, b, c, d] => Some(crate::geometry::Rect::from_corners(
            value(a)?,
            value(b)?,
            value(c)?,
            value(d)?,
        )),
        _ => None,
    }
}
