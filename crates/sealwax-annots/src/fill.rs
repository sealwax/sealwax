//! The fields of an interactive form filled, and given back the values they held: a value is
//! checked against what its field takes, written on the field, and shown by each of its widgets (an
//! appearance drawn for a text, a state for a button).

use std::collections::{BTreeMap, HashMap, HashSet};

use sealwax_core::{Dict, Document, Name, ObjId, Object, Result};

use crate::accept::{button_exports, takes};
use crate::fields::{Field, FieldKind, FieldValue, field_kind, fields, name_text, states, widgets};
use crate::flatten::Font;
use crate::{draw, flatten, pdf};

/// What filling a form did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[non_exhaustive]
pub struct Filled {
    /// The occurrences written: widgets of a field named in the values.
    pub occurrences: usize,
    /// Characters of text values that WinAnsiEncoding does not have, drawn as `?` in the
    /// appearance (the value itself keeps them).
    pub characters_replaced: usize,
    /// The names given that were not written, each field left as it was, in the order of their
    /// bytes: no field on the pages has that name, the field takes no value (a signature, a push
    /// button), a check box or radio button given a state none of its widgets has (a state given
    /// as its UTF-8 text while the document spells it `Fran#E7ais` included), and, filling
    /// [`FillOptions::strict`]ly, a value the field does not allow.
    pub refused: Vec<String>,
    /// Filling with [`FillOptions::keep_filled`]: the fields left as they were because they held
    /// another value, in the order of their names' bytes.
    pub kept: Vec<String>,
    /// Each field written, by full name: the value it holds now and the one it held before.
    pub written: BTreeMap<String, Written>,
}

/// A field written: its value, and the one it held before, each read as one text (a text or
/// choice field's value, several selected joined by `, `, empty when it has none; a button's
/// state, `Off` when it has none).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[non_exhaustive]
pub struct Written {
    pub value: String,
    pub previous: String,
}

impl Written {
    /// A field written `value`, which held `previous` before: what [`unfill_fields`] undoes.
    #[must_use]
    pub fn new(value: &str, previous: &str) -> Self {
        Self {
            value: value.to_owned(),
            previous: previous.to_owned(),
        }
    }
}

/// How [`fill_fields_with`] fills.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct FillOptions {
    /// Leave a field holding another value than the one given as it is (named in
    /// [`Filled::kept`]): a value typed by hand is not overwritten. An empty field, or a button
    /// `Off`, is filled.
    pub keep_filled: bool,
    /// Fill as a reader lets a person type: refuse (named in [`Filled::refused`], the field left
    /// as it was) a read-only field, a text longer than the field's maximum length, characters
    /// its font cannot draw (WinAnsiEncoding's, which would be drawn as `?`), and a choice the
    /// field does not offer (a combo box that takes typed text excepted).
    pub strict: bool,
}

impl FillOptions {
    /// Keep the fields holding another value, or not.
    #[must_use]
    pub fn keep_filled(mut self, keep: bool) -> Self {
        self.keep_filled = keep;
        self
    }

    /// Refuse what a reader would not let a person type, or not.
    #[must_use]
    pub fn strict(mut self, strict: bool) -> Self {
        self.strict = strict;
        self
    }
}

/// A value to fill a field with: text for a text or choice field, a state's name for a button
/// (its bytes, compared with the widget's states as the document spells them).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FillValue {
    Text(String),
    Bytes(Vec<u8>),
}

impl FillValue {
    pub(crate) fn bytes(&self) -> &[u8] {
        match self {
            Self::Text(text) => text.as_bytes(),
            Self::Bytes(bytes) => bytes,
        }
    }

    pub(crate) fn text(&self) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::Bytes(bytes) => name_text(bytes),
        }
    }
}

/// Fill the fields `values` names (by full name), every occurrence of each:
/// - a text or choice field gets the value (`/V`, on the field: the widget's parent when the widget
///   is a kid), and an appearance drawn for it, as a reader draws it (font size and colour of its
///   `/DA`, automatic size, alignment, maximum length); an empty value clears it;
/// - a button gets the state the value means, found in this order: the state of that name (its
///   bytes, never re-encoded); a state whose name reads as that text (`Fran#E7ais` for
///   `Français`); the state of the widget whose export value (`/Opt`) it is; `Off` for an empty
///   value or `off`, `no`, `n`, `false`, `0`, `unchecked`, `non`; and, for a button with one
///   state besides `Off` (a check box, a radio button alone), that state for `yes`, `y`, `on`,
///   `true`, `1`, `x`, `checked`, `oui` (trimmed, in any case). Each widget that has the state
///   shows it, the others `Off`, and the field's value becomes its name.
///
/// A name no field on the pages has, a signature field or push button, and a button given a value
/// that means none of its states, or could mean several, are refused, the field left as it was
/// ([`Filled::refused`]). Returns
/// the occurrences written, and each field written with the value it held before
/// ([`Filled::written`]).
///
/// # Errors
/// As [`fields`]; [`sealwax_core::Error::LimitExceeded`] when a new object cannot be numbered.
pub fn fill_fields(doc: &mut Document, values: &HashMap<String, FillValue>) -> Result<Filled> {
    fill_fields_with(doc, values, &FillOptions::default())
}

/// As [`fill_fields`], with `options`: the fields already holding another value kept
/// ([`FillOptions::keep_filled`]), what a reader would not let a person type refused
/// ([`FillOptions::strict`]).
///
/// # Errors
/// As [`fill_fields`].
#[expect(clippy::too_many_lines)]
pub fn fill_fields_with(
    doc: &mut Document,
    values: &HashMap<String, FillValue>,
    options: &FillOptions,
) -> Result<Filled> {
    let mut filled = Filled::default();
    let found = fields(doc, None)?;
    let by_name = by_name(&found);
    let mut names: Vec<&String> = values.keys().collect();
    names.sort();
    let buttons: HashSet<&str> = names
        .iter()
        .filter(|name| by_name.get(name.as_str()).is_some_and(|o| is_button(o)))
        .map(|name| name.as_str())
        .collect();
    let exports = button_exports(doc, &buttons)?;
    let mut accepted: HashMap<&str, FillValue> = HashMap::new();
    for name in names {
        let value = &values[name];
        let Some(occurrences) = by_name.get(name.as_str()) else {
            filled.refused.push(name.clone());
            continue;
        };
        let exported = exports.get(name.as_str()).map_or(&[][..], Vec::as_slice);
        let Some((written, value)) = takes(occurrences, value, exported, options.strict) else {
            filled.refused.push(name.clone());
            continue;
        };
        let previous = held(occurrences);
        if options.keep_filled && !empty(occurrences, &previous) && previous != written {
            filled.kept.push(name.clone());
            continue;
        }
        filled.written.insert(
            name.clone(),
            Written {
                value: written,
                previous,
            },
        );
        accepted.insert(name, value);
    }
    let acro_form = match doc.object(doc.catalog_id())? {
        Some(Object::Dict(catalog)) => {
            pdf::dict(doc, catalog.get(b"AcroForm"))?.unwrap_or_default()
        }
        _ => Dict::new(),
    };
    let mut font: Option<ObjId> = None;
    for page in doc.page_ids().into_iter().flatten() {
        doc.check_time()?;
        for widget in widgets(doc, page)? {
            let Some(value) = accepted.get(widget.name.as_str()) else {
                continue;
            };
            let Some(widget_id) = widget.id else {
                continue;
            };
            let kind = field_kind(doc, &widget.dict)?;
            let field_id = widget.field.unwrap_or(widget_id);
            match kind {
                FieldKind::CheckBox | FieldKind::Radio => {
                    let wanted = value.bytes();
                    let has_state = states(doc, &widget.dict)?
                        .iter()
                        .any(|state| state == wanted);
                    let state: &[u8] = if has_state && !wanted.is_empty() {
                        wanted
                    } else {
                        b"Off"
                    };
                    set_key(doc, widget_id, "AS", Object::Name(Name::from(state)))?;
                    let field_value: &[u8] = if wanted.is_empty() { b"Off" } else { wanted };
                    set_key(doc, field_id, "V", Object::Name(Name::from(field_value)))?;
                }
                FieldKind::Text | FieldKind::ComboBox | FieldKind::ListBox => {
                    let text = value.text();
                    set_key(
                        doc,
                        field_id,
                        "V",
                        Object::String(sealwax_core::encode_text_string(&text)),
                    )?;
                    if field_id != widget_id {
                        remove_key(doc, widget_id, "V")?;
                    }
                    let choice = kind != FieldKind::Text;
                    let Some(replaced) =
                        draw_text_widget(doc, &acro_form, widget_id, choice, &mut font)?
                    else {
                        continue;
                    };
                    filled.characters_replaced += replaced;
                }
                _ => continue,
            }
            filled.occurrences += 1;
        }
    }
    Ok(filled)
}

/// Draw the appearance of widget `widget_id` of a text field (or of a choice field, `choice`)
/// showing its field's value (`/V`, inherited), in the form's default appearance, in Helvetica
/// (`font`, added once); returns the characters drawn as `?`, or `None` for a widget without a
/// rectangle.
pub(crate) fn draw_text_widget(
    doc: &mut Document,
    acro_form: &Dict,
    widget_id: ObjId,
    choice: bool,
    font: &mut Option<ObjId>,
) -> Result<Option<usize>> {
    let Some(Object::Dict(dict)) = doc.object(widget_id)? else {
        return Ok(None);
    };
    let Some(rect) = pdf::rect(dict.get(b"Rect")) else {
        return Ok(None);
    };
    let field = flatten::text_field(doc, acro_form, &dict, choice)?;
    // Drawn in the widget's own frame: turned by `/MK /R`, its sides swap.
    let turns = flatten::widget_turns(doc, &dict)?;
    let (mut width, mut height) = (rect.x2 - rect.x1, rect.y2 - rect.y1);
    if turns % 2 == 1 {
        (width, height) = (height, width);
    }
    let (drawing, replaced) = draw::text_field(&field, width, height);
    let font_id = match *font {
        Some(id) => id,
        None => *font.insert(doc.add_object(flatten::font_dict(Font::Helvetica))?),
    };
    let mut fonts = Dict::new();
    fonts.insert("Helv", Object::Ref(font_id));
    let mut resources = Dict::new();
    resources.insert("Font", fonts);
    let form = doc.add_object(flatten::turned_form_stream(
        &drawing, width, height, resources, turns,
    ))?;
    let mut appearances = Dict::new();
    appearances.insert("N", Object::Ref(form));
    set_key(doc, widget_id, "AP", Object::Dict(appearances))?;
    Ok(Some(replaced))
}

/// Give each field `written` names the value it held before, unless it was changed since (its
/// value is no longer the one written) or refuses it: those are returned, in the order of their
/// names' bytes, left as they are. A name the form no longer has is passed over.
///
/// # Errors
/// As [`fill_fields`].
pub fn unfill_fields(
    doc: &mut Document,
    written: &BTreeMap<String, Written>,
) -> Result<Vec<String>> {
    let found = fields(doc, None)?;
    let by_name = by_name(&found);
    let mut kept = Vec::new();
    let mut restored = HashMap::new();
    for (name, field) in written {
        let Some(occurrences) = by_name.get(name.as_str()) else {
            continue;
        };
        if held(occurrences) != field.value {
            kept.push(name.clone());
            continue;
        }
        let value = if is_button(occurrences) {
            // The state as the document spells it: its bytes, which may not be UTF-8.
            occurrences
                .iter()
                .flat_map(|occurrence| &occurrence.button_states)
                .find(|state| name_text(state) == field.previous)
                .map_or_else(
                    || FillValue::Text(String::new()),
                    |state| FillValue::Bytes(state.clone()),
                )
        } else {
            FillValue::Text(field.previous.clone())
        };
        restored.insert(name.clone(), value);
    }
    let filled = fill_fields(doc, &restored)?;
    kept.extend(filled.refused);
    kept.sort();
    kept.dedup();
    Ok(kept)
}

/// The occurrences of each name.
fn by_name(found: &[Field]) -> HashMap<&str, Vec<&Field>> {
    let mut by_name: HashMap<&str, Vec<&Field>> = HashMap::new();
    for field in found {
        by_name.entry(field.name.as_str()).or_default().push(field);
    }
    by_name
}

fn is_button(occurrences: &[&Field]) -> bool {
    occurrences
        .first()
        .is_some_and(|field| matches!(field.kind, FieldKind::CheckBox | FieldKind::Radio))
}

/// A field's value as one text: a text or choice field's (several joined by `, `, empty when it
/// has none), a button's state (`Off` when it has none).
fn held(occurrences: &[&Field]) -> String {
    let Some(first) = occurrences.first() else {
        return String::new();
    };
    match &first.value {
        Some(FieldValue::Text(text)) => text.clone(),
        Some(FieldValue::Name(name)) => name_text(name),
        Some(FieldValue::List(list)) => list.join(", "),
        None if is_button(occurrences) => occurrences
            .iter()
            .filter_map(|occurrence| occurrence.state.as_deref())
            .find(|state| *state != b"Off")
            .map_or_else(|| "Off".to_owned(), name_text),
        None => String::new(),
    }
}

/// A field with no value: an empty text, a button `Off`.
fn empty(occurrences: &[&Field], value: &str) -> bool {
    value.is_empty() || (is_button(occurrences) && value == "Off")
}

fn set_key(doc: &mut Document, id: ObjId, key: &str, value: Object) -> Result<()> {
    match doc.object(id)? {
        Some(Object::Dict(mut dict)) => {
            dict.insert(key, value);
            doc.set_object(id, Object::Dict(dict));
        }
        Some(Object::Stream(mut stream)) => {
            stream.dict.insert(key, value);
            doc.set_object(id, Object::Stream(stream));
        }
        _ => {}
    }
    Ok(())
}

fn remove_key(doc: &mut Document, id: ObjId, key: &str) -> Result<()> {
    if let Some(Object::Dict(mut dict)) = doc.object(id)?
        && dict.remove(key.as_bytes()).is_some()
    {
        doc.set_object(id, Object::Dict(dict));
    }
    Ok(())
}
