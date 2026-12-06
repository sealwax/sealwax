//! What a field takes: the value it will hold once given one, and the state of a button a value
//! means.

use std::collections::{HashMap, HashSet};

use sealwax_core::{Document, Object, Result};

use crate::fields::{Field, FieldChoice, FieldKind, name_text, states, text_of, widgets};
use crate::fill::FillValue;
use crate::{pdf, text};

/// A button's export values, each with the state of its widget.
type Exports = Vec<(String, Vec<u8>)>;

/// The export values of the buttons `names` names (`/Opt`, one per widget in the order of the
/// field's `/Kids`), each with the state of its widget, by full name.
pub(crate) fn button_exports(
    doc: &Document,
    names: &HashSet<&str>,
) -> Result<HashMap<String, Exports>> {
    let mut exports: HashMap<String, Exports> = HashMap::new();
    if names.is_empty() {
        return Ok(exports);
    }
    for page in doc.page_ids().into_iter().flatten() {
        doc.check_time()?;
        for widget in widgets(doc, page)? {
            if !names.contains(widget.name.as_str()) {
                continue;
            }
            let Some(Object::Array(options)) = doc.inherited_entry(&widget.dict, b"Opt")? else {
                continue;
            };
            // The widget's place among its field's kids; a widget that is its own field is the
            // only one.
            let index = match (widget.field, widget.id) {
                (Some(field), Some(id)) if field != id => {
                    let Some(Object::Dict(parent)) = doc.object(field)? else {
                        continue;
                    };
                    let kids = match parent.get(b"Kids") {
                        Some(kids) => match pdf::resolved(doc, kids)? {
                            Some(Object::Array(kids)) => kids,
                            _ => continue,
                        },
                        None => continue,
                    };
                    let Some(index) = kids.iter().position(|kid| *kid == Object::Ref(id)) else {
                        continue;
                    };
                    index
                }
                _ => 0,
            };
            let Some(option) = options.get(index) else {
                continue;
            };
            let Some(export) = text_of(doc, option)? else {
                continue;
            };
            let Some(state) = states(doc, &widget.dict)?
                .into_iter()
                .find(|state| state.as_slice() != b"Off")
            else {
                continue;
            };
            exports
                .entry(widget.name.clone())
                .or_default()
                .push((export, state));
        }
    }
    Ok(exports)
}

/// Values that check a check box, whatever its state is named; compared trimmed, ignoring
/// case.
const CHECKED: [&str; 8] = ["yes", "y", "on", "true", "1", "x", "checked", "oui"];

/// Values that uncheck a button.
const UNCHECKED: [&str; 8] = ["", "off", "no", "n", "false", "0", "unchecked", "non"];

/// The state a button takes for `value`, by order of precedence: the state of that name (its
/// bytes); a state whose name reads as that text (`Fran#E7ais` for `Français`); the state of
/// the widget whose export value (`/Opt`) it is; `Off` for a value of [`UNCHECKED`]; the one
/// state other than `Off` its widgets have, for a value of [`CHECKED`]. Empty for `Off`; `None`
/// when no state is meant, or several could be.
fn button_state(
    occurrences: &[&Field],
    value: &FillValue,
    exports: &[(String, Vec<u8>)],
) -> Option<Vec<u8>> {
    let mut on: Vec<&Vec<u8>> = Vec::new();
    for state in occurrences.iter().flat_map(|o| &o.button_states) {
        if state.as_slice() != b"Off" && !on.contains(&state) {
            on.push(state);
        }
    }
    let wanted = value.bytes();
    if wanted == b"Off" {
        return Some(Vec::new());
    }
    if let Some(state) = on.iter().find(|state| state.as_slice() == wanted) {
        return Some((*state).clone());
    }
    let text = value.text();
    if let Some(state) = on.iter().find(|state| name_text(state) == text) {
        return Some((*state).clone());
    }
    if let Some((_, state)) = exports.iter().find(|(export, _)| *export == text) {
        return Some(state.clone());
    }
    let alias = text.trim().to_lowercase();
    if UNCHECKED.contains(&alias.as_str()) {
        return Some(Vec::new());
    }
    match on.as_slice() {
        [only] if CHECKED.contains(&alias.as_str()) => Some((*only).clone()),
        _ => None,
    }
}

/// The value the field will hold once given `value`, read as [`held`] reads it, and the value
/// to write (a button's state, by its bytes); `None` when the field refuses it.
pub(crate) fn takes(
    occurrences: &[&Field],
    value: &FillValue,
    exports: &[(String, Vec<u8>)],
    strict: bool,
) -> Option<(String, FillValue)> {
    let first = occurrences.first()?;
    if strict && first.read_only {
        return None;
    }
    match first.kind {
        FieldKind::CheckBox | FieldKind::Radio => {
            let state = button_state(occurrences, value, exports)?;
            let written = if state.is_empty() {
                "Off".to_owned()
            } else {
                name_text(&state)
            };
            Some((written, FillValue::Bytes(state)))
        }
        FieldKind::Text | FieldKind::ComboBox | FieldKind::ListBox => {
            let text = value.text();
            if strict {
                let drawn =
                    |c: char| matches!(c, '\n' | '\r' | '\t') || text::win_ansi(c).is_some();
                if !text.chars().all(drawn) {
                    return None;
                }
                let too_long = first.max_length.is_some_and(|max| {
                    i64::try_from(text.chars().count()).unwrap_or(i64::MAX) > max
                });
                if first.kind == FieldKind::Text && too_long {
                    return None;
                }
                let offered = first.choices.iter().any(|choice| match choice {
                    FieldChoice::Single(export) | FieldChoice::Pair { export, .. } => {
                        *export == text
                    }
                });
                if first.kind != FieldKind::Text && !text.is_empty() && !first.editable && !offered
                {
                    return None;
                }
            }
            Some((text.clone(), FillValue::Text(text)))
        }
        _ => None,
    }
}
