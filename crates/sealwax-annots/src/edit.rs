//! Retouches of fields a form already has: the name shown to users changed, the size of a
//! field's text set, a check box's state renamed, appearances taken away.

use sealwax_core::{Dict, Document, Name, ObjId, Object};

use crate::acroform::name_helvetica;
use crate::create::FIELD_FONT_SIZES;
use crate::fields::{Field, FieldKind, field_kind, fields, widgets};
use crate::fill::{draw_text_widget, empty, held};
use crate::{Error, Result, default_appearance, pdf};

fn invalid(what: &'static str) -> Error {
    Error::Pdf(sealwax_core::Error::InvalidArgument { what })
}

/// The widgets of the field named `name` (its full name), on every page: each widget's object
/// and dictionary, and its field's object.
fn widgets_of(doc: &Document, name: &str) -> Result<Vec<(ObjId, Dict, ObjId)>> {
    let mut found = Vec::new();
    for page in doc.page_ids().into_iter().flatten() {
        for widget in widgets(doc, page)? {
            if widget.name == name
                && let (Some(id), Some(field)) = (widget.id, widget.field)
            {
                found.push((id, widget.dict, field));
            }
        }
    }
    if found.is_empty() {
        return Err(invalid("field name"));
    }
    Ok(found)
}

/// Set the name shown to users (`/TU`) of the field named `name`, or remove it.
///
/// # Errors
/// [`sealwax_core::Error::InvalidArgument`] when no widget of the document belongs to a field of
/// that name.
pub fn set_field_label(doc: &mut Document, name: &str, label: Option<&str>) -> Result<()> {
    let mut fields: Vec<ObjId> = widgets_of(doc, name)?.into_iter().map(|w| w.2).collect();
    fields.dedup();
    for field in fields {
        let Some(Object::Dict(mut dict)) = doc.object(field)? else {
            continue;
        };
        match label {
            Some(label) => {
                dict.insert(
                    "TU",
                    Object::String(sealwax_core::encode_text_string(label)),
                );
            }
            None => {
                dict.remove(b"TU");
            }
        }
        doc.set_object(field, Object::Dict(dict));
    }
    Ok(())
}

/// Set the size of the text of the field named `name` (its full name), in points; 0 lets a
/// viewer fit the text to each widget. The field is a text field, a combo box or a list box.
///
/// Only the size changes in the default appearance the field takes today (`/DA`: its own, its
/// parents', else the form's), which is written on the field with the new size, its font and
/// its colour as they were. A widget with a default appearance of its own has its size changed
/// the same way, and the form's is left as it was. A default appearance that sets no font is
/// given Helvetica, which the form then names (`/Helv`), before the colour it sets; one that
/// says nothing, or whose `Tf` gives no font, becomes black Helvetica.
///
/// The widgets of a field holding a value are drawn again at the new size, in Helvetica as
/// [`fill_fields`](crate::fill_fields) draws them; those of an empty field keep their
/// appearance.
///
/// # Errors
/// [`sealwax_core::Error::InvalidArgument`] for a size that is neither 0 nor within
/// [`FIELD_FONT_SIZES`], when no widget of the document belongs to a field of that name, and for
/// a field of another kind (a button, a signature); the document is then left as it was.
pub fn set_field_font_size(doc: &mut Document, name: &str, size: f64) -> Result<()> {
    if size != 0.0 && !FIELD_FONT_SIZES.contains(&size) {
        return Err(invalid("font size"));
    }
    let widgets = widgets_of(doc, name)?;
    for (_, dict, _) in &widgets {
        let kind = field_kind(doc, dict)?;
        if !matches!(
            kind,
            FieldKind::Text | FieldKind::ComboBox | FieldKind::ListBox
        ) {
            return Err(invalid("field kind"));
        }
    }
    let acro_form = pdf::acro_form(doc)?;
    let mut helvetica = false;
    let mut fields: Vec<ObjId> = Vec::new();
    for (id, dict, field) in &widgets {
        if !fields.contains(field) {
            fields.push(*field);
            helvetica |= resize(doc, &acro_form, *field, size)?;
        }
        if id != field && dict.contains_key(b"DA") {
            helvetica |= resize(doc, &acro_form, *id, size)?;
        }
    }
    if helvetica {
        name_helvetica(doc)?;
    }
    redraw_filled(doc, name, &widgets)
}

/// Write on object `id` (a field, or a widget) the default appearance it takes, with `size`;
/// says whether that had to be Helvetica, for want of one setting a font.
fn resize(doc: &mut Document, acro_form: &Dict, id: ObjId, size: f64) -> Result<bool> {
    let Some(Object::Dict(mut dict)) = doc.object(id)? else {
        return Ok(false);
    };
    let taken = default_appearance::of(doc, acro_form, &dict)?.unwrap_or_default();
    let sized = default_appearance::sized(&taken, size);
    let helvetica = sized.is_none();
    let da = sized.unwrap_or_else(|| default_appearance::in_helvetica(&taken, size));
    dict.insert("DA", Object::String(da));
    doc.set_object(id, Object::Dict(dict));
    Ok(helvetica)
}

/// Draw again, as the form now says, the `widgets` of the field named `name`, when it holds a
/// value as filling reads one.
fn redraw_filled(doc: &mut Document, name: &str, widgets: &[(ObjId, Dict, ObjId)]) -> Result<()> {
    let found = fields(doc, None)?;
    let occurrences: Vec<&Field> = found.iter().filter(|field| field.name == name).collect();
    if empty(&occurrences, &held(&occurrences)) {
        return Ok(());
    }
    let acro_form = pdf::acro_form(doc)?;
    let mut font = None;
    for (id, dict, _) in widgets {
        let choice = field_kind(doc, dict)? != FieldKind::Text;
        draw_text_widget(doc, &acro_form, *id, choice, &mut font)?;
    }
    Ok(())
}

/// `dict`'s entry `key` (a dictionary, written in place or not), changed by `change`.
fn change_dict(
    doc: &mut Document,
    dict: &mut Dict,
    key: &[u8],
    change: impl FnOnce(&mut Dict),
) -> Result<()> {
    match dict.get(key).cloned() {
        Some(Object::Ref(id)) => {
            if let Some(Object::Dict(mut inner)) = doc.object(id)? {
                change(&mut inner);
                doc.set_object(id, Object::Dict(inner));
            }
        }
        Some(Object::Dict(mut inner)) => {
            change(&mut inner);
            dict.insert(key, Object::Dict(inner));
        }
        _ => {}
    }
    Ok(())
}

/// Rename the state that checks the check box named `name` (every state but `Off`) to `state`,
/// a name given as its bytes (`Fran\xE7ais` is written `/Fran#E7ais`): in its appearances
/// (`/AP /N`, `/AP /D`), its widgets' state (`/AS`) and its value (`/V`) when checked.
///
/// # Errors
/// [`sealwax_core::Error::InvalidArgument`] when no check box has that name, or for a state
/// that is empty or `Off`.
pub fn rename_button_state(doc: &mut Document, name: &str, state: &[u8]) -> Result<()> {
    if state.is_empty() || state == b"Off" {
        return Err(invalid("button state"));
    }
    let widgets = widgets_of(doc, name)?;
    for (_, dict, _) in &widgets {
        if field_kind(doc, dict)? != FieldKind::CheckBox {
            return Err(invalid("field name"));
        }
    }
    let renamed = |states: &mut Dict| {
        let checked: Vec<Vec<u8>> = states
            .iter()
            .map(|(key, _)| key.as_bytes().to_vec())
            .filter(|key| key != b"Off")
            .collect();
        for key in checked {
            if let Some(value) = states.remove(&key) {
                states.insert(Name::new(state.to_vec()), value);
            }
        }
    };
    let mut fields = Vec::new();
    for (id, mut dict, field) in widgets {
        match dict.get(b"AP").cloned() {
            Some(Object::Ref(ap)) => {
                if let Some(Object::Dict(mut appearances)) = doc.object(ap)? {
                    change_dict(doc, &mut appearances, b"N", renamed)?;
                    change_dict(doc, &mut appearances, b"D", renamed)?;
                    doc.set_object(ap, Object::Dict(appearances));
                }
            }
            Some(Object::Dict(mut appearances)) => {
                change_dict(doc, &mut appearances, b"N", renamed)?;
                change_dict(doc, &mut appearances, b"D", renamed)?;
                dict.insert("AP", Object::Dict(appearances));
            }
            _ => {}
        }
        if dict.get(b"AS").and_then(Object::as_name) != Some(b"Off".as_slice())
            && dict.contains_key(b"AS")
        {
            dict.insert("AS", Name::new(state.to_vec()));
        }
        doc.set_object(id, Object::Dict(dict));
        fields.push(field);
    }
    fields.dedup();
    for field in fields {
        let Some(Object::Dict(mut dict)) = doc.object(field)? else {
            continue;
        };
        if let Some(value) = dict.get(b"V").and_then(Object::as_name)
            && value != b"Off"
        {
            dict.insert("V", Name::new(state.to_vec()));
            doc.set_object(field, Object::Dict(dict));
        }
    }
    Ok(())
}

/// Take away the appearances (`/AP`) of the widgets of the field named `name`, as a document a
/// reader must draw them for; returns the widgets that had some.
///
/// # Errors
/// [`sealwax_core::Error::InvalidArgument`] when no widget of the document belongs to a field of
/// that name.
pub fn remove_field_appearances(doc: &mut Document, name: &str) -> Result<usize> {
    let mut removed = 0;
    for (id, mut dict, _) in widgets_of(doc, name)? {
        if dict.remove(b"AP").is_some() {
            removed += 1;
            doc.set_object(id, Object::Dict(dict));
        }
    }
    Ok(removed)
}
