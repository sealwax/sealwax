//! The fields of an interactive form, as their widgets place them on the pages, read (ISO 32000-1,
//! 12.7); `fill` writes their values.
//!
//! A field shows on a page through its widgets, each one occurrence of it: a name repeated on two
//! pages is two occurrences, never merged here. The value is the field's (`/V`, inherited from its
//! parents); a button shows the state its widget's `/AS` names. Names of button states are bytes,
//! kept as the document spells them: a state is written back as it was read, never re-encoded.

use sealwax_core::{Dict, Document, ObjId, Object, Rect, Result, decode_text_string};

use crate::flatten::Normal;
use crate::{default_appearance, draw, flatten, pdf};

/// Field flags (ISO 32000-1, 12.7.3.1, 12.7.4.2, 12.7.4.4).
const READ_ONLY: i64 = 1;

const REQUIRED: i64 = 1 << 1;

const RADIO: i64 = 1 << 15;

const PUSH_BUTTON: i64 = 1 << 16;

const COMBO: i64 = 1 << 17;

const EDIT: i64 = 1 << 18;

/// What a field is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[non_exhaustive]
pub enum FieldKind {
    Text,
    CheckBox,
    Radio,
    PushButton,
    /// A choice shown as a drop-down list (combo box).
    ComboBox,
    /// A choice shown as a scrolling list.
    ListBox,
    Signature,
    /// A field of no known type.
    Other,
}

/// A field's value.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum FieldValue {
    /// A text string: a text or a choice field's.
    Text(String),
    /// A name: a button's state, or a choice given as a name. Its bytes, as the document has them.
    Name(Vec<u8>),
    /// Several values: a list box with more than one selected.
    List(Vec<String>),
}

/// One option of a choice field.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum FieldChoice {
    /// The value is what is shown.
    Single(String),
    /// The value exported, and what is shown.
    Pair { export: String, display: String },
}

/// One occurrence of a field: a widget on a page.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Field {
    /// The full name: the partial names (`/T`) from the top of the form, joined by periods.
    pub name: String,
    /// The name shown to users (`/TU`).
    pub label: Option<String>,
    pub kind: FieldKind,
    /// The page the widget is on, from 0.
    pub page_index: usize,
    /// The widget's rectangle, in the page's default user space (unrotated, y up).
    pub rect: Rect,
    /// The page's crop box, in the same space.
    pub crop_box: Rect,
    /// The field's value (`/V`, inherited).
    pub value: Option<FieldValue>,
    /// A button's current state (`/AS`), its bytes.
    pub state: Option<Vec<u8>>,
    pub required: bool,
    pub read_only: bool,
    /// The maximum length of a text field (`/MaxLen`).
    pub max_length: Option<i64>,
    /// A text field set in as many cells as its maximum length, a character a cell: its `Comb`
    /// flag, which counts only with a maximum length, on a field that is neither multiline,
    /// nor a password, nor a file to select.
    pub comb: bool,
    /// A choice field's options (`/Opt`).
    pub choices: Vec<FieldChoice>,
    /// A combo box that takes text typed beside its options (`Edit`).
    pub editable: bool,
    /// A button's states, the names of its normal appearances (`/AP /N`), as the document spells
    /// them (bytes), `Off` included, in the order of their bytes.
    pub button_states: Vec<Vec<u8>>,
    /// A button's caption (`/MK /CA`).
    pub button_caption: Option<String>,
    /// The size of the field's text in points, as its default appearance sets it (`/DA`: the
    /// widget's own, else the field's or its parents', else the form's). 0 when a viewer fits
    /// the text to the widget, and when nothing sets a size.
    pub font_size: f64,
}

/// A widget of a page, and the field it belongs to.
pub(crate) struct Widget {
    /// The widget's object, when it is one (not written in place in `/Annots`).
    pub(crate) id: Option<ObjId>,
    pub(crate) dict: Dict,
    /// The terminal field: the widget itself when it has a `/T`, else its parent.
    pub(crate) field: Option<ObjId>,
    pub(crate) name: String,
}

/// The widgets of page `index`, in the order of its `/Annots`.
pub(crate) fn widgets(doc: &Document, page: ObjId) -> Result<Vec<Widget>> {
    let Some(Object::Dict(page)) = doc.object(page)? else {
        return Ok(Vec::new());
    };
    let items = match page.get(b"Annots") {
        Some(annots) => match pdf::resolved(doc, annots)? {
            Some(Object::Array(items)) => items,
            _ => Vec::new(),
        },
        None => Vec::new(),
    };
    if u64::try_from(items.len()).unwrap_or(u64::MAX) > doc.limits().max_annotations {
        return Err(sealwax_core::Error::LimitExceeded {
            what: "max_annotations",
        });
    }
    let mut found = Vec::new();
    for item in items {
        let Some(Object::Dict(dict)) = pdf::resolved(doc, &item)? else {
            continue;
        };
        if dict.get(b"Subtype").and_then(Object::as_name) != Some(b"Widget") {
            continue;
        }
        let id = item.as_ref_id();
        let field = if dict.contains_key(b"T") {
            id
        } else {
            dict.get(b"Parent").and_then(Object::as_ref_id)
        };
        let name = full_name(doc, &dict)?;
        found.push(Widget {
            id,
            dict,
            field,
            name,
        });
    }
    Ok(found)
}

/// The full name of the field a widget belongs to: its partial names from the top, each decoded as
/// the text string it is, joined by periods.
fn full_name(doc: &Document, widget: &Dict) -> Result<String> {
    let mut parts = Vec::new();
    let mut current = widget.clone();
    for _ in 0..pdf::MAX_DEPTH {
        if let Some(Object::String(part)) = current.get(b"T") {
            parts.push(decode_text_string(part));
        }
        match pdf::dict(doc, current.get(b"Parent"))? {
            Some(parent) => current = parent,
            None => break,
        }
    }
    parts.reverse();
    Ok(parts.join("."))
}

pub(crate) fn field_kind(doc: &Document, widget: &Dict) -> Result<FieldKind> {
    let flags = pdf::inherited(doc, widget, b"Ff")?
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    Ok(
        match pdf::inherited(doc, widget, b"FT")?
            .as_ref()
            .and_then(Object::as_name)
        {
            Some(b"Tx") => FieldKind::Text,
            Some(b"Btn") if flags & PUSH_BUTTON != 0 => FieldKind::PushButton,
            Some(b"Btn") if flags & RADIO != 0 => FieldKind::Radio,
            Some(b"Btn") => FieldKind::CheckBox,
            Some(b"Ch") if flags & COMBO != 0 => FieldKind::ComboBox,
            Some(b"Ch") => FieldKind::ListBox,
            Some(b"Sig") => FieldKind::Signature,
            _ => FieldKind::Other,
        },
    )
}

/// A name's bytes as text: UTF-8 when they are, Latin-1 otherwise.
#[must_use]
pub fn name_text(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => bytes.iter().map(|b| char::from(*b)).collect(),
    }
}

fn value_of(doc: &Document, value: &Object) -> Result<Option<FieldValue>> {
    Ok(match value {
        Object::String(bytes) => Some(FieldValue::Text(decode_text_string(bytes))),
        Object::Name(name) => Some(FieldValue::Name(name.as_bytes().to_vec())),
        Object::Array(items) => {
            let mut values = Vec::new();
            for item in items {
                match pdf::resolved(doc, item)? {
                    Some(Object::String(bytes)) => values.push(decode_text_string(&bytes)),
                    Some(Object::Name(name)) => values.push(name_text(name.as_bytes())),
                    _ => {}
                }
            }
            Some(FieldValue::List(values))
        }
        _ => None,
    })
}

pub(crate) fn text_of(doc: &Document, value: &Object) -> Result<Option<String>> {
    Ok(match pdf::resolved(doc, value)? {
        Some(Object::String(bytes)) => Some(decode_text_string(&bytes)),
        Some(Object::Name(name)) => Some(name_text(name.as_bytes())),
        _ => None,
    })
}

/// The names of a widget's normal appearances, in the order of their bytes.
pub(crate) fn states(doc: &Document, widget: &Dict) -> Result<Vec<Vec<u8>>> {
    Ok(match flatten::normal_appearance(doc, widget)? {
        Some(Normal::States(states)) => states
            .iter()
            .map(|(name, _)| name.as_bytes().to_vec())
            .collect(),
        _ => Vec::new(),
    })
}

/// The occurrences of fields on page `page_index` (from 0), in the order of its widgets; every
/// page's when `page_index` is `None`.
///
/// # Errors
/// [`sealwax_core::Error::LimitExceeded`] for a page with more annotations than
/// `max_annotations`; [`sealwax_core::Error::Timeout`] past the deadline;
/// [`sealwax_core::Error::InvalidArgument`] for a page the document does not have.
pub fn fields(doc: &Document, page_index: Option<usize>) -> Result<Vec<Field>> {
    let pages = doc.page_ids();
    let geometry = doc.geometry();
    let indexes: Vec<usize> = match page_index {
        Some(index) if index < pages.len() => vec![index],
        Some(_) => {
            return Err(sealwax_core::Error::InvalidArgument { what: "page index" });
        }
        None => (0..pages.len()).collect(),
    };
    let acro_form = pdf::acro_form(doc)?;
    let mut found = Vec::new();
    for index in indexes {
        doc.check_time()?;
        let (Some(Some(page)), Some(page_geometry)) = (pages.get(index), geometry.get(index))
        else {
            continue;
        };
        for widget in widgets(doc, *page)? {
            let crop_box = page_geometry.crop_box;
            if let Some(field) = occurrence(doc, &acro_form, widget, index, crop_box)? {
                found.push(field);
            }
        }
    }
    Ok(found)
}

/// The occurrence `widget` is of its field, on page `page_index` (from 0) whose crop box is
/// `crop_box`: what the widget says and what it inherits from the field and from the form
/// `acro_form`. None for a widget without a rectangle.
fn occurrence(
    doc: &Document,
    acro_form: &Dict,
    widget: Widget,
    page_index: usize,
    crop_box: Rect,
) -> Result<Option<Field>> {
    let dict = &widget.dict;
    let Some(rect) = pdf::rect(dict.get(b"Rect")) else {
        return Ok(None);
    };
    let kind = field_kind(doc, dict)?;
    let flags = pdf::inherited(doc, dict, b"Ff")?
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let value = match pdf::inherited(doc, dict, b"V")? {
        Some(value) => value_of(doc, &value)?,
        None => None,
    };
    let label = match pdf::inherited(doc, dict, b"TU")? {
        Some(value) => text_of(doc, &value)?,
        None => None,
    };
    let choices = choices(doc, dict)?;
    let button_states = button_states(doc, dict, kind)?;
    let button_caption = button_caption(doc, dict, kind)?;
    let font_size = default_appearance::size_of(doc, acro_form, dict)?;
    let max_length = pdf::inherited(doc, dict, b"MaxLen")?.and_then(|v| v.as_i64());
    Ok(Some(Field {
        name: widget.name,
        label,
        kind,
        page_index,
        rect,
        crop_box,
        value,
        state: shown_state(dict),
        required: flags & REQUIRED != 0,
        read_only: flags & READ_ONLY != 0,
        max_length,
        comb: kind == FieldKind::Text && draw::combed(flags, max_length),
        choices,
        editable: kind == FieldKind::ComboBox && flags & EDIT != 0,
        button_states,
        button_caption,
        font_size,
    }))
}

/// The state the widget of a button shows (`/AS`), its bytes.
fn shown_state(dict: &Dict) -> Option<Vec<u8>> {
    dict.get(b"AS")
        .and_then(Object::as_name)
        .map(<[u8]>::to_vec)
}

/// The states of a check box or of a radio button; none for a field of another kind.
fn button_states(doc: &Document, dict: &Dict, kind: FieldKind) -> Result<Vec<Vec<u8>>> {
    if matches!(kind, FieldKind::CheckBox | FieldKind::Radio) {
        states(doc, dict)
    } else {
        Ok(Vec::new())
    }
}

/// The choices a field offers (`/Opt`, inherited): each a text, or an export value and the text
/// shown for it. An option that is neither is passed over.
fn choices(doc: &Document, dict: &Dict) -> Result<Vec<FieldChoice>> {
    let mut choices = Vec::new();
    if let Some(Object::Array(options)) = pdf::inherited(doc, dict, b"Opt")? {
        for option in &options {
            match pdf::resolved(doc, option)? {
                Some(Object::Array(pair)) => {
                    if let [export, display] = pair.as_slice()
                        && let (Some(export), Some(display)) =
                            (text_of(doc, export)?, text_of(doc, display)?)
                    {
                        choices.push(FieldChoice::Pair { export, display });
                    }
                }
                Some(other) => {
                    if let Some(text) = text_of(doc, &other)? {
                        choices.push(FieldChoice::Single(text));
                    }
                }
                None => {}
            }
        }
    }
    Ok(choices)
}

/// What a button's widget shows on it (`/MK /CA`); none for a field of another kind.
fn button_caption(doc: &Document, dict: &Dict, kind: FieldKind) -> Result<Option<String>> {
    let button = matches!(
        kind,
        FieldKind::CheckBox | FieldKind::Radio | FieldKind::PushButton
    );
    if !button {
        return Ok(None);
    }
    match pdf::dict(doc, dict.get(b"MK"))? {
        Some(characteristics) => match characteristics.get(b"CA") {
            Some(value) => text_of(doc, value),
            None => Ok(None),
        },
        None => Ok(None),
    }
}

/// Every occurrence's value, by full name, in the order the occurrences come: a text or choice
/// field's value, a button's state (`/AS`, `Off` when it has none), each as text (a name's bytes
/// read as UTF-8, else Latin-1).
///
/// # Errors
/// As [`fields`].
pub fn field_values(doc: &Document) -> Result<Vec<(String, Vec<String>)>> {
    let mut values: Vec<(String, Vec<String>)> = Vec::new();
    for field in fields(doc, None)? {
        let value = match field.kind {
            FieldKind::CheckBox | FieldKind::Radio => {
                name_text(field.state.as_deref().unwrap_or(b"Off"))
            }
            _ => match field.value {
                Some(FieldValue::Text(text)) => text,
                Some(FieldValue::Name(name)) => name_text(&name),
                Some(FieldValue::List(list)) => list.join(", "),
                None => String::new(),
            },
        };
        match values.iter_mut().find(|(name, _)| *name == field.name) {
            Some((_, list)) => list.push(value),
            None => values.push((field.name, vec![value])),
        }
    }
    Ok(values)
}
