//! Form fields read and filled.

use std::collections::HashMap;

use js_sys::{Array, Object, Uint8Array};
use sealwax_annots::{
    FieldChoice, FieldKind, FieldValue, FillOptions, FillValue, Written, fields, fill_fields_with,
};
use wasm_bindgen::prelude::*;

use crate::document::Document;
use crate::errors::{argument, core_error};
use crate::values::{bytes, count, get, rect, set};

/// The options of a choice field: a text, or an export value and the text shown for it.
fn choice_array(choices: &[FieldChoice]) -> Array {
    choices
        .iter()
        .map(|choice| match choice {
            FieldChoice::Single(text) => JsValue::from(text.as_str()),
            FieldChoice::Pair { export, display } => {
                Array::of2(&export.as_str().into(), &display.as_str().into()).into()
            }
        })
        .collect()
}

#[allow(clippy::cast_precision_loss)]
pub(crate) fn field(field: &sealwax_annots::Field) -> Object {
    let object = Object::new();
    set(&object, "name", field.name.as_str());
    set(
        &object,
        "label",
        field.label.clone().map_or(JsValue::NULL, JsValue::from),
    );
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
    set(&object, "kind", kind);
    set(&object, "pageNumber", count(field.page_index + 1));
    set(&object, "rect", rect(field.rect));
    set(&object, "cropBox", rect(field.crop_box));
    let value = match &field.value {
        Some(FieldValue::Text(text)) => JsValue::from(text.as_str()),
        Some(FieldValue::Name(name)) => JsValue::from(sealwax_annots::name_text(name)),
        Some(FieldValue::List(list)) => list
            .iter()
            .map(|item| JsValue::from(item.as_str()))
            .collect::<Array>()
            .into(),
        None => JsValue::NULL,
    };
    set(&object, "value", value);
    set(
        &object,
        "state",
        field
            .state
            .as_deref()
            .map_or(JsValue::NULL, |state| bytes(state).into()),
    );
    set(&object, "required", field.required);
    set(&object, "readOnly", field.read_only);
    set(&object, "editable", field.editable);
    set(
        &object,
        "maxLength",
        field
            .max_length
            .map_or(JsValue::NULL, |length| JsValue::from_f64(length as f64)),
    );
    set(&object, "comb", field.comb);
    set(&object, "choices", choice_array(&field.choices));
    let states: Array = field
        .button_states
        .iter()
        .map(|state| JsValue::from(bytes(state)))
        .collect();
    set(&object, "buttonStates", states);
    set(
        &object,
        "buttonCaption",
        field
            .button_caption
            .clone()
            .map_or(JsValue::NULL, JsValue::from),
    );
    set(&object, "fontSize", field.font_size);
    object
}

#[wasm_bindgen]
impl Document {
    /// The occurrences of the form's fields on page `pageIndex` (from 0), every page's when
    /// left out: one per widget, a name repeated on several widgets never merged.
    ///
    /// # Errors
    /// A `PdfError`, or a `RangeError` for a page the document does not have.
    #[wasm_bindgen(unchecked_return_type = "Field[]")]
    pub fn fields(&self, page_index: Option<usize>) -> Result<Array, JsValue> {
        fields(&self.inner, page_index)
            .map(|found| found.iter().map(|f| JsValue::from(field(f))).collect())
            .map_err(|error| core_error(&error))
    }

    /// Fill the fields `values` names, by full name, every occurrence of each: a text or choice
    /// field gets the text and an appearance drawn for it (an empty text clears it). A button
    /// gets the state named, given as bytes exactly as `buttonStates` spells it or as text; or
    /// the state of its widget whose export value (`/Opt`) it is; `false`, an empty value, "off",
    /// "no", "0" and the like turn it `Off`; `true`, "yes", "on", "1", "x" and the like check a
    /// button that has one state besides `Off` (a check box). With `keepFilled`, a field holding another
    /// value is left as it is (`kept`); with `strict`, what a reader would not let a person type
    /// is refused (a read-only field, a text longer than its maximum length or with characters its
    /// font cannot draw, a choice the field does not offer).
    ///
    /// # Errors
    /// A `PdfError`, or a `RangeError` for a value that is neither text nor bytes.
    #[wasm_bindgen(js_name = fillFields, unchecked_return_type = "Filled")]
    pub fn fill_fields(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "Record<string, string | boolean | Uint8Array>")]
        values: JsValue,
        #[wasm_bindgen(
            unchecked_optional_param_type = "{ keepFilled?: boolean; strict?: boolean }"
        )]
        options: Option<JsValue>,
    ) -> Result<Object, JsValue> {
        let mut wanted = HashMap::new();
        for entry in Object::entries(&Object::from(values)).iter() {
            let pair = Array::from(&entry);
            let name = pair
                .get(0)
                .as_string()
                .ok_or_else(|| argument("a field's name must be a string"))?;
            let value = pair.get(1);
            let value = if let Some(text) = value.as_string() {
                FillValue::Text(text)
            } else if let Some(flag) = value.as_bool() {
                // A check box checked or not; a text field gets the word.
                FillValue::Text(if flag { "true" } else { "false" }.into())
            } else if value.is_instance_of::<Uint8Array>() {
                FillValue::Bytes(Uint8Array::from(value).to_vec())
            } else {
                return Err(argument(
                    "each value must be a string, a boolean or a Uint8Array",
                ));
            };
            wanted.insert(name, value);
        }
        let flag = |key: &str| {
            options
                .as_ref()
                .and_then(|o| get(o, key))
                .is_some_and(|v| v.is_truthy())
        };
        let options = FillOptions::default()
            .keep_filled(flag("keepFilled"))
            .strict(flag("strict"));
        let filled = fill_fields_with(&mut self.inner, &wanted, &options)
            .map_err(|error| core_error(&error))?;
        let object = Object::new();
        set(&object, "occurrences", count(filled.occurrences));
        set(
            &object,
            "charactersReplaced",
            count(filled.characters_replaced),
        );
        let names = |names: &[String]| -> Array {
            names
                .iter()
                .map(|name| JsValue::from(name.as_str()))
                .collect()
        };
        set(&object, "refused", names(&filled.refused));
        set(&object, "kept", names(&filled.kept));
        let written = Object::new();
        for (name, field) in &filled.written {
            let entry = Object::new();
            set(&entry, "value", field.value.as_str());
            set(&entry, "previous", field.previous.as_str());
            set(&written, name, entry);
        }
        set(&object, "written", written);
        Ok(object)
    }

    /// Undo a filling: each field `written` names (as `fillFields` returned it) gets back the
    /// value it held before, unless it was changed since or refuses it. Returns those, left as
    /// they are; a name the form no longer has is passed over.
    ///
    /// # Errors
    /// A `PdfError`, or a `RangeError` for an entry without its `value` and `previous`.
    #[wasm_bindgen(js_name = unfillFields, unchecked_return_type = "string[]")]
    pub fn unfill_fields(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "Record<string, Written>")] written: JsValue,
    ) -> Result<Array, JsValue> {
        let mut fields = std::collections::BTreeMap::new();
        for entry in Object::entries(&Object::from(written)).iter() {
            let pair = Array::from(&entry);
            let name = pair
                .get(0)
                .as_string()
                .ok_or_else(|| argument("a field's name must be a string"))?;
            let field = pair.get(1);
            let text = |key: &str| get(&field, key).and_then(|v| v.as_string());
            let (Some(value), Some(previous)) = (text("value"), text("previous")) else {
                return Err(argument("each field written needs its value and previous"));
            };
            fields.insert(name, Written::new(&value, &previous));
        }
        let kept = sealwax_annots::unfill_fields(&mut self.inner, &fields)
            .map_err(|error| core_error(&error))?;
        Ok(kept
            .iter()
            .map(|name| JsValue::from(name.as_str()))
            .collect())
    }

    /// Every occurrence's value, by full name: a text or choice field's value, a button's state
    /// (`Off` when it has none), each as text.
    ///
    /// # Errors
    /// A `PdfError`.
    #[wasm_bindgen(js_name = fieldValues, unchecked_return_type = "Record<string, string[]>")]
    pub fn field_values(&self) -> Result<Object, JsValue> {
        let values =
            sealwax_annots::field_values(&self.inner).map_err(|error| core_error(&error))?;
        let object = Object::new();
        for (name, occurrences) in values {
            let list: Array = occurrences
                .iter()
                .map(|value| JsValue::from(value.as_str()))
                .collect();
            set(&object, &name, list);
        }
        Ok(object)
    }
}
