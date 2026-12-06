//! The form of a document (`/AcroForm`) as creating fields needs it: found and stored, its fonts,
//! the tree of its fields, the place a rectangle given on the page as it shows has in user space.

use sealwax_core::{Dict, Document, ObjId, Object, Rect, Rotation};

use crate::default_appearance;
use crate::flatten::{Font, font_dict};
use crate::{Error, Result, pdf};

/// A node of the form's field tree, from its `/Fields` down.
pub(crate) struct FormNode {
    /// Its full name; empty for a node without a partial name of its own nor above it.
    pub(crate) name: String,
    /// Its object, when it is one.
    pub(crate) id: Option<ObjId>,
    /// It has a partial name (`/T`) and none of its kids has: a field that holds a value.
    pub(crate) terminal: bool,
}

/// How many bytes the names of the form's fields take while its tree is walked, copies queued
/// for the kids included.
const MAX_NAME_BYTES: usize = 1 << 24;

/// The nodes of the form's field tree, those without a widget on a page included; 32 levels deep,
/// 100,000 nodes and 16 MiB of names at most, each once.
pub(crate) fn form_tree(doc: &Document) -> Result<Vec<FormNode>> {
    let (form, _) = form(doc)?;
    let top = match form.get(b"Fields") {
        Some(value) => match pdf::resolved(doc, value)? {
            Some(Object::Array(top)) => top,
            _ => return Ok(Vec::new()),
        },
        None => return Ok(Vec::new()),
    };
    let mut nodes = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut stack: Vec<(Object, String, usize)> =
        top.into_iter().map(|f| (f, String::new(), 0)).collect();
    let mut name_bytes = 0usize;
    while let Some((value, parent, depth)) = stack.pop() {
        if depth > 32 || nodes.len() > 100_000 || name_bytes > MAX_NAME_BYTES {
            break;
        }
        let id = match value {
            Object::Ref(id) if !seen.insert(id) => continue,
            Object::Ref(id) => Some(id),
            _ => None,
        };
        let Some(Object::Dict(node)) = pdf::resolved(doc, &value)? else {
            continue;
        };
        let named = matches!(node.get(b"T"), Some(Object::String(_)));
        let name = full_name(parent, &node);
        let kids = match node.get(b"Kids") {
            Some(kids) => match pdf::resolved(doc, kids)? {
                Some(Object::Array(kids)) => kids,
                _ => Vec::new(),
            },
            None => Vec::new(),
        };
        let mut named_kids = false;
        for kid in &kids {
            if let Some(Object::Dict(kid)) = pdf::resolved(doc, kid)? {
                named_kids |= kid.contains_key(b"T");
            }
        }
        // The node and each kid queued keep a copy of the name.
        name_bytes = name_bytes.saturating_add(name.len().saturating_mul(kids.len() + 1));
        nodes.push(FormNode {
            name: name.clone(),
            id,
            terminal: named && !named_kids,
        });
        if name_bytes <= MAX_NAME_BYTES {
            stack.extend(kids.into_iter().map(|kid| (kid, name.clone(), depth + 1)));
        }
    }
    Ok(nodes)
}

/// The full name of `node` under the parent named `parent`: its partial name (`/T`) after a
/// period, decoded as the text string it is, or the parent's name when it has none.
fn full_name(mut parent: String, node: &Dict) -> String {
    if let Some(Object::String(partial)) = node.get(b"T") {
        if !parent.is_empty() {
            parent.push('.');
        }
        parent.push_str(&sealwax_core::decode_text_string(partial));
    }
    parent
}

/// The matrix from a page as it shows (turned by `rotation`, from the top-left corner of
/// `crop_box`, y down) to its default user space: [`shown_to_user`]'s, for a drawing.
pub(crate) fn shown_matrix(crop_box: Rect, rotation: Rotation) -> [f64; 6] {
    match rotation {
        Rotation::None => [1.0, 0.0, 0.0, -1.0, crop_box.x1, crop_box.y2],
        Rotation::Quarter => [0.0, 1.0, 1.0, 0.0, crop_box.x1, crop_box.y1],
        Rotation::Half => [-1.0, 0.0, 0.0, 1.0, crop_box.x2, crop_box.y1],
        Rotation::ThreeQuarters => [0.0, -1.0, -1.0, 0.0, crop_box.x2, crop_box.y2],
    }
}

/// `rect` given on a page as it shows (turned by `rotation`, from the top-left corner of
/// `crop_box`, y down) in the page's default user space; `None` without area.
pub(crate) fn shown_to_user(rect: [f64; 4], crop_box: Rect, rotation: Rotation) -> Option<Rect> {
    if !rect.iter().all(|v| v.is_finite()) {
        return None;
    }
    let point = |u: f64, v: f64| -> (f64, f64) {
        match rotation {
            Rotation::None => (crop_box.x1 + u, crop_box.y2 - v),
            Rotation::Quarter => (crop_box.x1 + v, crop_box.y1 + u),
            Rotation::Half => (crop_box.x2 - u, crop_box.y1 + v),
            Rotation::ThreeQuarters => (crop_box.x2 - v, crop_box.y2 - u),
        }
    };
    let (ax, ay) = point(rect[0], rect[1]);
    let (bx, by) = point(rect[2], rect[3]);
    let user = Rect::from_corners(ax.min(bx), ay.min(by), ax.max(bx), ay.max(by));
    (user.x2 > user.x1 && user.y2 > user.y1).then_some(user)
}

/// The fonts fields created use, in the form's resources.
pub(crate) struct FormFonts {
    pub(crate) check: ObjId,
}

/// The form's fonts, `/Helv` and `/ZaDb` added to its resources when it has none of those
/// names, and the form created when the document has none.
pub(crate) fn form_fonts(doc: &mut Document) -> Result<FormFonts> {
    let (mut form, location) = form(doc)?;
    let mut resources = pdf::dict(doc, form.get(b"DR"))?.unwrap_or_default();
    let mut fonts = pdf::dict(doc, resources.get(b"Font"))?.unwrap_or_default();
    named_font(doc, &mut fonts, "Helv", Font::Helvetica)?;
    let check = named_font(doc, &mut fonts, "ZaDb", Font::ZapfDingbats)?;
    resources.insert("Font", fonts);
    form.insert("DR", resources);
    if !form.contains_key(b"DA") {
        form.insert("DA", Object::String(default_appearance::helvetica(0.0)));
    }
    if !form.contains_key(b"Fields") {
        form.insert("Fields", Object::Array(Vec::new()));
    }
    store_form(doc, form, location)?;
    Ok(FormFonts { check })
}

/// Helvetica under the name `/Helv` among the form's fonts, when the form names no font so;
/// nothing else of the form changes.
pub(crate) fn name_helvetica(doc: &mut Document) -> Result<()> {
    let (mut form, location) = form(doc)?;
    let mut resources = pdf::dict(doc, form.get(b"DR"))?.unwrap_or_default();
    let mut fonts = pdf::dict(doc, resources.get(b"Font"))?.unwrap_or_default();
    if fonts.contains_key(b"Helv") {
        return Ok(());
    }
    named_font(doc, &mut fonts, "Helv", Font::Helvetica)?;
    resources.insert("Font", fonts);
    form.insert("DR", resources);
    store_form(doc, form, location)
}

/// The object of the font `fonts` (a form's `/DR /Font`) names `name`: the one it has, made an
/// object of its own when it was written in place, else `kind`, added under that name.
fn named_font(doc: &mut Document, fonts: &mut Dict, name: &str, kind: Font) -> Result<ObjId> {
    let id = match fonts.get(name.as_bytes()) {
        Some(Object::Ref(id)) => return Ok(*id),
        Some(Object::Dict(font)) => doc.add_object(Object::Dict(font.clone()))?,
        _ => doc.add_object(font_dict(kind))?,
    };
    fonts.insert(name, Object::Ref(id));
    Ok(id)
}

/// Where the form's dictionary is written.
pub(crate) enum FormLocation {
    /// In the catalog.
    Inline,
    /// An object of its own.
    Object(ObjId),
}

/// The form (an empty one when the document has none), and where it is written.
pub(crate) fn form(doc: &Document) -> Result<(Dict, FormLocation)> {
    let Some(Object::Dict(catalog)) = doc.object(doc.catalog_id())? else {
        return Err(Error::Pdf(sealwax_core::Error::Malformed));
    };
    Ok(match catalog.get(b"AcroForm") {
        Some(Object::Ref(id)) => match doc.object(*id)? {
            Some(Object::Dict(form)) => (form, FormLocation::Object(*id)),
            _ => (Dict::new(), FormLocation::Inline),
        },
        Some(Object::Dict(form)) => (form.clone(), FormLocation::Inline),
        _ => (Dict::new(), FormLocation::Inline),
    })
}

pub(crate) fn store_form(doc: &mut Document, form: Dict, location: FormLocation) -> Result<()> {
    match location {
        FormLocation::Object(id) => doc.set_object(id, Object::Dict(form)),
        FormLocation::Inline => {
            let catalog_id = doc.catalog_id();
            if let Some(Object::Dict(mut catalog)) = doc.object(catalog_id)? {
                catalog.insert("AcroForm", form);
                doc.set_object(catalog_id, Object::Dict(catalog));
            }
        }
    }
    Ok(())
}

/// `field` added to the form's `/Fields`.
pub(crate) fn add_to_form(doc: &mut Document, field: ObjId) -> Result<()> {
    let (mut form, location) = form(doc)?;
    let mut list = match form.get(b"Fields") {
        Some(Object::Ref(id)) => match doc.object(*id)? {
            Some(Object::Array(list)) => list,
            _ => Vec::new(),
        },
        Some(Object::Array(list)) => list.clone(),
        _ => Vec::new(),
    };
    list.push(Object::Ref(field));
    form.insert("Fields", Object::Array(list));
    store_form(doc, form, location)
}

/// `widget` added to the annotations of `page`.
pub(crate) fn add_to_page(doc: &mut Document, page: ObjId, widget: ObjId) -> Result<()> {
    let Some(Object::Dict(mut dict)) = doc.object(page)? else {
        return Err(Error::Pdf(sealwax_core::Error::Malformed));
    };
    match dict.get(b"Annots").cloned() {
        Some(Object::Ref(id)) => {
            let mut list = match doc.object(id)? {
                Some(Object::Array(list)) => list,
                _ => Vec::new(),
            };
            list.push(Object::Ref(widget));
            doc.set_object(id, Object::Array(list));
        }
        Some(Object::Array(mut list)) => {
            list.push(Object::Ref(widget));
            dict.insert("Annots", Object::Array(list));
            doc.set_object(page, Object::Dict(dict));
        }
        _ => {
            dict.insert("Annots", Object::Array(vec![Object::Ref(widget)]));
            doc.set_object(page, Object::Dict(dict));
        }
    }
    Ok(())
}
