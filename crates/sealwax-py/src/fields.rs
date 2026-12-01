//! Form fields read and filled.

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict, PyList};

use crate::document::Document;
use crate::errors::run;

/// The options of a choice field: a text, or an export value and the text shown for it.
fn choice_list<'py>(
    py: Python<'py>,
    choices: &[pdf::annots::FieldChoice],
) -> PyResult<Bound<'py, PyList>> {
    use pdf::annots::FieldChoice;
    let list = PyList::empty(py);
    for choice in choices {
        match choice {
            FieldChoice::Single(text) => list.append(text)?,
            FieldChoice::Pair { export, display } => list.append((export, display))?,
        }
    }
    Ok(list)
}

fn field_dict<'py>(py: Python<'py>, field: &pdf::annots::Field) -> PyResult<Bound<'py, PyDict>> {
    use pdf::annots::{FieldKind, FieldValue};
    let dict = PyDict::new(py);
    dict.set_item("name", &field.name)?;
    dict.set_item("label", &field.label)?;
    let kind = match field.kind {
        FieldKind::Text => "text",
        FieldKind::CheckBox => "checkbox",
        FieldKind::Radio => "radio",
        FieldKind::PushButton => "push_button",
        FieldKind::ComboBox => "combo_box",
        FieldKind::ListBox => "list_box",
        FieldKind::Signature => "signature",
        _ => "other",
    };
    dict.set_item("kind", kind)?;
    dict.set_item("page_number", field.page_index + 1)?;
    let rect = |r: pdf::Rect| (r.x1, r.y1, r.x2, r.y2);
    dict.set_item("rect", rect(field.rect))?;
    dict.set_item("crop_box", rect(field.crop_box))?;
    match &field.value {
        Some(FieldValue::Text(text)) => dict.set_item("value", text)?,
        Some(FieldValue::Name(name)) => {
            dict.set_item("value", pdf::annots::name_text(name))?;
        }
        Some(FieldValue::List(list)) => dict.set_item("value", list)?,
        None => dict.set_item("value", py.None())?,
    }
    dict.set_item("state", field.state.as_ref().map(|s| PyBytes::new(py, s)))?;
    dict.set_item("required", field.required)?;
    dict.set_item("read_only", field.read_only)?;
    dict.set_item("max_length", field.max_length)?;
    dict.set_item("comb", field.comb)?;
    dict.set_item("editable", field.editable)?;
    dict.set_item("choices", choice_list(py, &field.choices)?)?;
    let states: Vec<Bound<'py, PyBytes>> = field
        .button_states
        .iter()
        .map(|state| PyBytes::new(py, state))
        .collect();
    dict.set_item("button_states", states)?;
    dict.set_item("button_caption", &field.button_caption)?;
    dict.set_item("font_size", field.font_size)?;
    Ok(dict)
}

#[pymethods]
impl Document {
    /// The occurrences of the form's fields on page `page_index` (from 0), every page's when
    /// None: one per widget, a name repeated on several widgets never merged. Each is a dict:
    /// `name` (full name), `label` (`/TU`), `kind` ("text", "checkbox", "radio",
    /// "push_button", "combo_box", "list_box", "signature", "other"), `page_number` (from 1),
    /// `rect` and `crop_box` (x1, y1, x2, y2 in the page's default user space, y up), `value`
    /// (text, a list for several selections, or None), `state` (a button's `/AS`, bytes),
    /// `required`, `read_only`, `max_length`, `comb` (a text field set a character a cell),
    /// `choices` (text, or (export, display) pairs),
    /// `button_states` (the names of its appearances, bytes as the document spells them),
    /// `button_caption`, `font_size` (the size of its text in points, as its `/DA`, its
    /// parents' or the form's sets it; 0 when a viewer fits the text, or nothing sets one).
    #[pyo3(signature = (page_index=None))]
    fn fields<'py>(
        &self,
        py: Python<'py>,
        page_index: Option<usize>,
    ) -> PyResult<Vec<Bound<'py, PyDict>>> {
        let inner = &self.inner;
        let found = run(py, || Ok(pdf::annots::fields(inner, page_index)?))?;
        found.iter().map(|field| field_dict(py, field)).collect()
    }

    /// Fill the fields `values` names, by full name, every occurrence of each: a text or choice
    /// field gets the text, and an appearance drawn for it (an empty text clears it). A button
    /// gets the state named, given as bytes exactly as `button_states` spells it or as text; or
    /// the state of its widget whose export value (`/Opt`) it is; `False`, an empty value, "off",
    /// "no", "false", "0" and the like turn it `Off`; `True`, "yes", "on", "true", "1", "x" and
    /// the like check a button that has one state besides `Off` (a check box).
    ///
    /// Returns `occurrences` (written), `characters_replaced` (characters the appearance's font
    /// does not have, drawn as `?`; the value keeps them), `refused` (the names not written, each
    /// field left as it was: no field of that name on the pages, a signature or push button, a
    /// button given a state none of its widgets has, and with `strict` a value the field does not
    /// allow), `kept` (with `keep_filled`, the fields left as they were because they held another
    /// value) and `written` (each field written: `value`, and `previous`, the value it held; a
    /// button's state, `Off` when it has none). `strict` refuses what a reader would not let a
    /// person type: a read-only field, a text longer than its maximum length or with characters
    /// its font cannot draw, a choice the field does not offer.
    #[pyo3(signature = (values, *, keep_filled = false, strict = false))]
    fn fill_fields<'py>(
        &mut self,
        py: Python<'py>,
        values: &Bound<'py, PyDict>,
        keep_filled: bool,
        strict: bool,
    ) -> PyResult<Bound<'py, PyDict>> {
        let mut wanted = std::collections::HashMap::new();
        for (key, value) in values.iter() {
            let name: String = key.extract()?;
            let value = if let Ok(bytes) = value.cast::<PyBytes>() {
                pdf::annots::FillValue::Bytes(bytes.as_bytes().to_vec())
            } else if let Ok(flag) = value.cast::<PyBool>() {
                // A check box checked or not; a text field gets the word.
                pdf::annots::FillValue::Text(if flag.is_true() { "true" } else { "false" }.into())
            } else if let Ok(text) = value.extract::<String>() {
                pdf::annots::FillValue::Text(text)
            } else {
                return Err(PyValueError::new_err(
                    "each value must be str, bytes or bool",
                ));
            };
            wanted.insert(name, value);
        }
        let options = pdf::annots::FillOptions::default()
            .keep_filled(keep_filled)
            .strict(strict);
        let inner = &mut self.inner;
        let filled = run(py, || {
            Ok(pdf::annots::fill_fields_with(inner, &wanted, &options)?)
        })?;
        let dict = PyDict::new(py);
        dict.set_item("occurrences", filled.occurrences)?;
        dict.set_item("characters_replaced", filled.characters_replaced)?;
        dict.set_item("refused", filled.refused)?;
        dict.set_item("kept", filled.kept)?;
        let written = PyDict::new(py);
        for (name, field) in filled.written {
            let entry = PyDict::new(py);
            entry.set_item("value", field.value)?;
            entry.set_item("previous", field.previous)?;
            written.set_item(name, entry)?;
        }
        dict.set_item("written", written)?;
        Ok(dict)
    }

    /// Undo a filling: each field `written` names (as `fill_fields` returned it) gets back the
    /// value it held before, unless it was changed since or refuses it. Returns those, left as
    /// they are; a name the form no longer has is passed over.
    fn unfill_fields(
        &mut self,
        py: Python<'_>,
        written: std::collections::BTreeMap<String, std::collections::HashMap<String, String>>,
    ) -> PyResult<Vec<String>> {
        let mut fields = std::collections::BTreeMap::new();
        for (name, field) in written {
            let (Some(value), Some(previous)) = (field.get("value"), field.get("previous")) else {
                return Err(PyValueError::new_err(
                    "each field written needs its value and previous",
                ));
            };
            fields.insert(name, pdf::annots::Written::new(value, previous));
        }
        let inner = &mut self.inner;
        run(py, || Ok(pdf::annots::unfill_fields(inner, &fields)?))
    }

    /// Every occurrence's value, by full name: a text or choice field's text, a button's state
    /// (`/AS`; "Off" when it has none) read as UTF-8, else Latin-1.
    fn field_values<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let inner = &self.inner;
        let values = run(py, || Ok(pdf::annots::field_values(inner)?))?;
        let dict = PyDict::new(py);
        for (name, list) in values {
            dict.set_item(name, list)?;
        }
        Ok(dict)
    }
}
