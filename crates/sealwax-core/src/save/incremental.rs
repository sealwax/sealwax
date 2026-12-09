//! The incremental save: the input bytes untouched, then the objects modified and added, then a
//! cross-reference section of the same kind as the last one, whose `/Prev` points to it.

use crate::document::Document;
use crate::error::{Error, Result};
use crate::object::{Dict, Object};
use crate::save::check;
use crate::save::xref::{Entry, digest, finish};
use crate::serialize;
use crate::serialize::SameRefs;
use crate::trailer::XrefKind;

#[expect(clippy::too_many_lines)]
pub(crate) fn incremental(doc: &Document) -> Result<Vec<u8>> {
    doc.check_time()?;
    let base = doc.base_trailer();
    if base.encrypted() {
        return Err(Error::Unsupported {
            what: "incremental save of an encrypted document",
        });
    }
    let mut out = doc.data().to_vec();
    if doc.overlay().is_empty() && doc.info_id() == base.info() {
        return Ok(out);
    }
    let Some(prev) = base
        .startxref
        .filter(|_| base.is_sound(doc.pdf(), doc.limits()))
    else {
        return Err(Error::Unsupported {
            what: "incremental save of a document whose cross-reference is damaged",
        });
    };
    if doc.has_direct_pages() {
        return Err(Error::Unsupported {
            what: "incremental save of a document whose pages are written in its page tree",
        });
    }
    if !matches!(out.last(), Some(b'\n' | b'\r')) {
        out.push(b'\n');
    }

    let mut changed = doc
        .overlay()
        .iter()
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut pages = Vec::new();
    if !doc.appended.is_empty() {
        let invalid = || Error::Unsupported {
            what: "appending pages to a damaged page tree",
        };
        let catalog = doc.object(doc.catalog_id())?.ok_or_else(invalid)?;
        let root = catalog
            .as_dict()
            .and_then(|d| d.get(b"Pages"))
            .and_then(Object::as_ref_id)
            .ok_or_else(invalid)?;
        let Some(Object::Dict(mut tree)) = doc.object(root)? else {
            return Err(invalid());
        };
        let children = match tree.get(b"Kids") {
            Some(Object::Ref(id)) => doc.object(*id)?,
            other => other.cloned(),
        };
        let Some(Object::Array(mut kids)) = children else {
            return Err(invalid());
        };
        for (id, geometry) in &doc.appended {
            doc.check_time()?;
            let Some(Object::Dict(mut page)) = doc.object(*id)? else {
                return Err(invalid());
            };
            page.insert("Parent", root);
            // The new page's geometry and resources were set independently of this tree.
            if tree.contains_key(b"CropBox") && !page.contains_key(b"CropBox") {
                let media = page.get(b"MediaBox").cloned().ok_or_else(invalid)?;
                page.insert("CropBox", media);
            }
            if tree.contains_key(b"Rotate") && !page.contains_key(b"Rotate") {
                page.insert("Rotate", i64::from(geometry.rotation.degrees()));
            }
            if tree.contains_key(b"Resources") && !page.contains_key(b"Resources") {
                page.insert("Resources", Dict::new());
            }
            kids.push(Object::Ref(*id));
            pages.push((*id, Object::Dict(page)));
        }
        tree.insert("Kids", Object::Array(kids));
        tree.insert(
            "Count",
            i64::try_from(doc.page_count()).map_err(|_| invalid())?,
        );
        pages.push((root, Object::Dict(tree)));
        changed.extend(pages.iter().map(|(id, object)| (id, object)));
    }
    let mut entries = Vec::new();
    for (id, object) in changed {
        doc.check_time()?;
        entries.push((id.number, Entry::InFile(out.len(), id.generation)));
        serialize::indirect(&mut out, *id, object, &SameRefs);
    }

    let second_id = digest(&out, doc.limits())?;
    let first_id = base
        .id()
        .map_or_else(|| second_id.clone(), |(first, _)| first);
    let mut trailer = base.dict.clone();
    // What described the previous section, or its stream, does not carry over.
    for key in [
        &b"Prev"[..],
        b"XRefStm",
        b"Type",
        b"W",
        b"Index",
        b"Filter",
        b"DecodeParms",
        b"Length",
        b"DL",
        b"F",
        b"FFilter",
        b"FDecodeParms",
    ] {
        trailer.remove(key);
    }
    match doc.info_id() {
        Some(info) => trailer.insert("Info", info),
        None => trailer.remove(b"Info"),
    };
    trailer.insert(
        "ID",
        vec![Object::String(first_id), Object::String(second_id)],
    );
    trailer.insert("Prev", i64::try_from(prev).unwrap_or(i64::MAX));

    let highest = entries.iter().map(|(number, _)| *number).max().unwrap_or(0);
    let xref_number = match base.kind {
        XrefKind::Stream => Some(doc.next_free_number()?),
        XrefKind::Table => None,
    };
    let size = [
        base.size().unwrap_or(0),
        highest + 1,
        xref_number.map_or(0, |n| n + 1),
    ]
    .into_iter()
    .max()
    .unwrap_or(1);
    trailer.insert("Size", size);
    finish(&mut out, base.kind, entries, trailer, xref_number);
    check(doc, &out, true, None)?;
    Ok(out)
}
