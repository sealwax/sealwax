//! JavaScript values read and made: properties, numbers, rectangles, bytes.

use js_sys::{Array, Object, Reflect, Uint8Array};
use sealwax_core::Rect;
use wasm_bindgen::prelude::*;

/// `value[key]`, when it is set (not undefined nor null).
pub(crate) fn get(value: &JsValue, key: &str) -> Option<JsValue> {
    if !value.is_object() {
        return None;
    }
    Reflect::get(value, &JsValue::from_str(key))
        .ok()
        .filter(|v| !v.is_undefined() && !v.is_null())
}

pub(crate) fn set(target: &Object, key: &str, value: impl Into<JsValue>) {
    let _ = Reflect::set(target, &JsValue::from_str(key), &value.into());
}

pub(crate) fn numbers(values: &[f64]) -> Array {
    values.iter().map(|v| JsValue::from_f64(*v)).collect()
}

pub(crate) fn rect(rect: Rect) -> Array {
    numbers(&[rect.x1, rect.y1, rect.x2, rect.y2])
}

/// A count as a JavaScript number (exact up to 2^53, past any count sealwax makes).
#[allow(clippy::cast_precision_loss)]
pub(crate) fn count(value: usize) -> JsValue {
    JsValue::from_f64(value as f64)
}

pub(crate) fn bytes(data: &[u8]) -> Uint8Array {
    Uint8Array::from(data)
}
