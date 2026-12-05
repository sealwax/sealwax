//! Signature fields taken out of a form (ISO 32000-1, 12.7.4.5 and 12.8): those a caller names,
//! with their widgets and the certification's lock one of them set, and the document's validation
//! data once nothing is signed any more. So a document changed after it was signed can be signed
//! again in fields of the same names.

use std::collections::HashSet;

use sealwax_core::{Dict, Document, ObjId, Object};

use crate::acroform::{form, form_tree, store_form};
use crate::fields::{FieldKind, field_kind};
use crate::{Result, page, pdf};

/// A signature field of the form.
struct SignatureField {
    /// Its full name.
    name: String,
    id: ObjId,
    dict: Dict,
}

/// A node taken out of the field tree: a signature field named, or a parent it left without
/// kids.
struct Removed {
    id: ObjId,
    /// Its widgets: itself when merged with its widget, its kids that are widgets.
    widgets: Vec<ObjId>,
    /// Its value, a signature dictionary, when that is an object of its own.
    value: Option<ObjId>,
}

/// Take out of the form the signature fields whose full name starts with `prefix`, signed or
/// empty (document timestamps included): each field, from its parent's `/Kids` or the form's
/// `/Fields`, and its widgets, from the pages. A parent they leave without kids goes the same
/// way, with the value it hands down, a signature included; a parent that keeps other kids keeps
/// its value, which they still hold. The certification's lock (`/Perms /DocMDP`) goes when one of
/// the values taken out is the certification; a lock another signature set stays. When no
/// signature field is left signed, the validation data (`/DSS`) goes, and the form's `/SigFlags`
/// then says only that signature fields exist, or goes with the last of them. Returns how many
/// signature fields were taken out, the parents gone with them not counted: 0 when no signature
/// field has such a name, the document then left as it was.
///
/// The name is the caller's to give: which signatures are its own is not guessed. An empty
/// prefix takes every signature field out, those without a partial name of their own included.
///
/// The signatures taken out are still in the bytes the document was opened from: save it in
/// full ([`Document::save`]), which writes only what is still reached. An incremental save, which
/// would keep them, is refused from then on ([`Document::mark_redacted`]). A tagged document's
/// structure tree no longer reaches the widgets taken out
/// ([`Document::untie_removed_annotations`]); their values (each signature dictionary written
/// over with null) and their appearances are taken out of them as well, for anything else that
/// may still reach them. An encrypted document is saved decrypted, unless its save options
/// encrypt it again.
///
/// A signature of another name stays in the document, but the full save rewrites the bytes it
/// signed: `verify_signatures` (sealwax-sign) then finds it broken, and signing the document
/// again is refused unless broken signatures are allowed; a certification, which must be the
/// first signature, is refused whatever. `/DSS` stays with it, and keeps the certificates and
/// revocation data gathered for the signatures taken out.
///
/// # Errors
/// [`crate::Error::Pdf`] when the document cannot be read, or past its deadline.
pub fn remove_signatures(doc: &mut Document, prefix: &str) -> Result<usize> {
    let mut removed = named(doc, prefix)?;
    let count = removed.len();
    if count == 0 {
        return Ok(0);
    }
    let fields: HashSet<ObjId> = removed.iter().map(|node| node.id).collect();
    for parent in detach(doc, &fields)? {
        if let Some(Object::Dict(dict)) = doc.object(parent)? {
            removed.push(removal(doc, parent, &dict)?);
        }
    }
    let widgets: HashSet<ObjId> = removed
        .iter()
        .flat_map(|node| node.widgets.clone())
        .collect();
    let values: HashSet<ObjId> = removed.iter().filter_map(|node| node.value).collect();
    remove_widgets(doc, &widgets)?;
    doc.untie_removed_annotations()?;
    release_certification(doc, &values)?;
    empty_removed(doc, &removed)?;
    forget_signatures(doc)?;
    doc.mark_redacted();
    Ok(count)
}

/// The signature fields of the form, as the census of `sealwax-core` counts them: the nodes of
/// the field tree that are fields and none of whose kids is one, whose type, their own or handed
/// down, is `/Sig`.
fn signature_fields(doc: &Document) -> Result<Vec<SignatureField>> {
    let mut found = Vec::new();
    for node in form_tree(doc)? {
        doc.check_time()?;
        let Some(id) = node.id else {
            continue;
        };
        let Some(Object::Dict(dict)) = doc.object(id)? else {
            continue;
        };
        if !is_field(&dict)
            || has_field_kids(doc, &dict)?
            || field_kind(doc, &dict)? != FieldKind::Signature
        {
            continue;
        }
        found.push(SignatureField {
            name: node.name,
            id,
            dict,
        });
    }
    Ok(found)
}

/// Whether a node of the field tree is a field, not a widget alone: at the top of the tree, or
/// with a partial name or a type of its own.
fn is_field(node: &Dict) -> bool {
    node.contains_key(b"T") || node.contains_key(b"FT") || !node.contains_key(b"Parent")
}

/// The kids of `node` (`/Kids`, in place or referred to).
fn kids(doc: &Document, node: &Dict) -> Result<Vec<Object>> {
    Ok(match node.get(b"Kids") {
        Some(kids) => match pdf::resolved(doc, kids)? {
            Some(Object::Array(kids)) => kids,
            _ => Vec::new(),
        },
        None => Vec::new(),
    })
}

/// Whether one of the kids of `node` is a field: has a partial name or a type of its own.
fn has_field_kids(doc: &Document, node: &Dict) -> Result<bool> {
    for kid in kids(doc, node)? {
        doc.check_time()?;
        if let Some(Object::Dict(kid)) = pdf::resolved(doc, &kid)?
            && (kid.contains_key(b"T") || kid.contains_key(b"FT"))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The signature fields of the form whose full name starts with `prefix`.
fn named(doc: &Document, prefix: &str) -> Result<Vec<Removed>> {
    let mut found = Vec::new();
    for field in signature_fields(doc)? {
        if field.name.starts_with(prefix) {
            found.push(removal(doc, field.id, &field.dict)?);
        }
    }
    Ok(found)
}

/// What goes with the node `id` (`node`) of the field tree: its widgets and its value.
fn removal(doc: &Document, id: ObjId, node: &Dict) -> Result<Removed> {
    Ok(Removed {
        id,
        widgets: widgets(doc, id, node)?,
        value: node.get(b"V").and_then(Object::as_ref_id),
    })
}

/// The widgets of the node `id` (`field`) of the field tree: itself when merged with its widget,
/// and its kids that are widgets.
fn widgets(doc: &Document, id: ObjId, field: &Dict) -> Result<Vec<ObjId>> {
    let mut found = Vec::new();
    if field.get(b"Subtype").and_then(Object::as_name) == Some(b"Widget") {
        found.push(id);
    }
    for kid in kids(doc, field)?.iter().filter_map(Object::as_ref_id) {
        doc.check_time()?;
        if let Some(Object::Dict(widget)) = doc.object(kid)?
            && widget.get(b"Subtype").and_then(Object::as_name) == Some(b"Widget")
        {
            found.push(kid);
        }
    }
    Ok(found)
}

/// `items` without the references to `ids`.
fn without(items: Vec<Object>, ids: &HashSet<ObjId>) -> Vec<Object> {
    items.into_iter().filter(|item| !names(item, ids)).collect()
}

/// Whether `item` refers to one of `ids`.
fn names(item: &Object, ids: &HashSet<ObjId>) -> bool {
    item.as_ref_id().is_some_and(|id| ids.contains(&id))
}

/// Take `fields` out of the field tree: out of their parents' `/Kids`, and out of the form's
/// `/Fields` and calculation order. A parent they leave without kids goes the same way, and so on
/// up the tree. Returns those parents.
fn detach(doc: &mut Document, fields: &HashSet<ObjId>) -> Result<Vec<ObjId>> {
    let mut gone = fields.clone();
    let mut emptied = Vec::new();
    let mut level = fields.clone();
    // Each round takes out only nodes not yet gone: a loop of `/Parent` ends.
    while !level.is_empty() {
        let mut next = HashSet::new();
        for parent in parents(doc, &level)? {
            if !gone.contains(&parent) && leave_kids(doc, parent, &gone)? {
                next.insert(parent);
            }
        }
        gone.extend(&next);
        emptied.extend(next.iter().copied());
        level = next;
    }
    leave_form(doc, &gone)?;
    Ok(emptied)
}

/// The parents (`/Parent`) of `nodes` in the field tree.
fn parents(doc: &Document, nodes: &HashSet<ObjId>) -> Result<HashSet<ObjId>> {
    let mut found = HashSet::new();
    for &node in nodes {
        doc.check_time()?;
        if let Some(Object::Dict(dict)) = doc.object(node)?
            && let Some(parent) = dict.get(b"Parent").and_then(Object::as_ref_id)
        {
            found.insert(parent);
        }
    }
    Ok(found)
}

/// Take `gone` out of the `/Kids` of `parent`: whether it had one of them, and is left without
/// kids.
fn leave_kids(doc: &mut Document, parent: ObjId, gone: &HashSet<ObjId>) -> Result<bool> {
    let Some(Object::Dict(mut dict)) = doc.object(parent)? else {
        return Ok(false);
    };
    if !kids(doc, &dict)?.iter().any(|kid| names(kid, gone)) {
        return Ok(false);
    }
    if let Some(list) = pdf::changed_array(doc, dict.get(b"Kids"), |items| without(items, gone))? {
        dict.insert("Kids", list);
        doc.set_object(parent, Object::Dict(dict.clone()));
    }
    Ok(kids(doc, &dict)?.is_empty())
}

/// Take `gone` out of the form's `/Fields` and calculation order.
fn leave_form(doc: &mut Document, gone: &HashSet<ObjId>) -> Result<()> {
    let (mut form, location) = form(doc)?;
    let mut changed = false;
    for key in ["Fields", "CO"] {
        if let Some(list) =
            pdf::changed_array(doc, form.get(key.as_bytes()), |items| without(items, gone))?
        {
            form.insert(key, list);
            changed = true;
        }
    }
    if changed {
        store_form(doc, form, location)?;
    }
    Ok(())
}

/// Take `widgets` out of the annotations of every page that has one of them.
fn remove_widgets(doc: &mut Document, widgets: &HashSet<ObjId>) -> Result<()> {
    for page_id in doc.page_ids().into_iter().flatten() {
        doc.check_time()?;
        let Some(Object::Dict(page)) = doc.object(page_id)? else {
            continue;
        };
        let Some(annots) = page.get(b"Annots") else {
            continue;
        };
        let Some(Object::Array(items)) = pdf::resolved(doc, annots)? else {
            continue;
        };
        if items.iter().any(|item| names(item, widgets)) {
            page::store_annotations(doc, page_id, without(items, widgets))?;
        }
    }
    Ok(())
}

/// Take the certification's lock (`/Perms /DocMDP`) out when it names one of `values`, and
/// `/Perms` with it when nothing else is left in it.
fn release_certification(doc: &mut Document, values: &HashSet<ObjId>) -> Result<()> {
    let catalog_id = doc.catalog_id();
    let Some(Object::Dict(mut catalog)) = doc.object(catalog_id)? else {
        return Ok(());
    };
    let Some(mut perms) = pdf::dict(doc, catalog.get(b"Perms"))? else {
        return Ok(());
    };
    let lock = perms.get(b"DocMDP").and_then(Object::as_ref_id);
    if !lock.is_some_and(|id| values.contains(&id)) {
        return Ok(());
    }
    perms.remove(b"DocMDP");
    match catalog.get(b"Perms").and_then(Object::as_ref_id) {
        Some(id) if !perms.is_empty() => doc.set_object(id, Object::Dict(perms)),
        _ => {
            if perms.is_empty() {
                catalog.remove(b"Perms");
            } else {
                catalog.insert("Perms", perms);
            }
            doc.set_object(catalog_id, Object::Dict(catalog));
        }
    }
    Ok(())
}

/// Empty the fields and widgets taken out, for anything that may still reach them once the pages,
/// the form and the structure tree no longer do: their values and appearances taken out of them,
/// each value that is an object of its own written over with null.
fn empty_removed(doc: &mut Document, removed: &[Removed]) -> Result<()> {
    for node in removed {
        doc.check_time()?;
        strip(doc, node.id, &[b"V", b"AP"])?;
        for &widget in &node.widgets {
            strip(doc, widget, &[b"AP"])?;
        }
        if let Some(value) = node.value {
            doc.set_object(value, Object::Null);
        }
    }
    Ok(())
}

/// Take `keys` out of the dictionary that object `id` is.
fn strip(doc: &mut Document, id: ObjId, keys: &[&[u8]]) -> Result<()> {
    let Some(Object::Dict(mut dict)) = doc.object(id)? else {
        return Ok(());
    };
    let before = dict.len();
    for key in keys {
        dict.remove(key);
    }
    if dict.len() != before {
        doc.set_object(id, Object::Dict(dict));
    }
    Ok(())
}

/// When no signature field of the form is left signed: its validation data taken out, and its
/// signature flags lowered to what is left.
fn forget_signatures(doc: &mut Document) -> Result<()> {
    let left = signature_fields(doc)?;
    for field in &left {
        if is_signed(doc, &field.dict)? {
            return Ok(());
        }
    }
    remove_validation_data(doc)?;
    lower_signature_flags(doc, !left.is_empty())
}

/// Whether a signature field holds a signature: its value, or the one a parent hands down to it,
/// is a signature dictionary. The rule the census of `sealwax-core` counts signed fields by, read
/// here on the document as changed.
fn is_signed(doc: &Document, field: &Dict) -> Result<bool> {
    Ok(matches!(
        pdf::inherited(doc, field, b"V")?,
        Some(Object::Dict(_))
    ))
}

/// Take the document security store (`/DSS`) out of the catalog.
fn remove_validation_data(doc: &mut Document) -> Result<()> {
    let catalog_id = doc.catalog_id();
    if let Some(Object::Dict(mut catalog)) = doc.object(catalog_id)?
        && catalog.remove(b"DSS").is_some()
    {
        doc.set_object(catalog_id, Object::Dict(catalog));
    }
    Ok(())
}

/// The form's `/SigFlags`, when it has some, left saying only that signature fields exist (1)
/// when `fields_left`, else taken out.
fn lower_signature_flags(doc: &mut Document, fields_left: bool) -> Result<()> {
    let (mut form, location) = form(doc)?;
    if !form.contains_key(b"SigFlags") {
        return Ok(());
    }
    if fields_left {
        form.insert("SigFlags", 1i64);
    } else {
        form.remove(b"SigFlags");
    }
    store_form(doc, form, location)?;
    Ok(())
}
