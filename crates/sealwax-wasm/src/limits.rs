//! `Limits`: what processing a document may spend, and the options a document is opened with.

use js_sys::Array;
use sealwax_core::{Limits, OpenOptions};
use wasm_bindgen::prelude::*;

use crate::errors::argument;
use crate::values::get;

/// A whole number of `value[key]`, at least 0.
fn bound(value: &JsValue, key: &str) -> Result<Option<u64>, JsValue> {
    let Some(number) = get(value, key) else {
        return Ok(None);
    };
    match number.as_f64() {
        Some(n)
            if n.is_finite() && n >= 0.0 && n.fract() == 0.0 && n <= 9_007_199_254_740_991.0 =>
        {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            Ok(Some(n as u64))
        }
        _ => Err(argument(&format!(
            "limits.{key} must be a whole number >= 0"
        ))),
    }
}

/// The limits a `Limits` object describes, their deadline counted from now.
pub(crate) fn limits(value: Option<JsValue>) -> Result<Limits, JsValue> {
    let Some(value) = value.filter(JsValue::is_object) else {
        return Ok(Limits::default());
    };
    let mut limits = if get(&value, "unbounded").is_some_and(|v| v.is_truthy()) {
        Limits::unbounded()
    } else {
        Limits::default()
    };
    let fields: [(&str, &mut u64); 10] = [
        ("maxOperators", &mut limits.max_operators),
        ("maxShownBytes", &mut limits.max_shown_bytes),
        ("maxPageCost", &mut limits.max_page_cost),
        ("maxImagePixels", &mut limits.max_image_pixels),
        ("maxMeshBytes", &mut limits.max_mesh_bytes),
        ("maxCodeRange", &mut limits.max_code_range),
        ("maxStreamBytes", &mut limits.max_stream_bytes),
        ("maxAnnotations", &mut limits.max_annotations),
        ("maxRenderPixels", &mut limits.max_render_pixels),
        ("maxRenderBytes", &mut limits.max_render_bytes),
    ];
    for (key, field) in fields {
        if let Some(number) = bound(&value, key)? {
            *field = number;
        }
    }
    if let Some(period) = get(&value, "minDashPeriod") {
        match period.as_f64() {
            Some(p) if p.is_finite() && p >= 0.0 => limits.min_dash_period = p,
            _ => {
                return Err(argument(
                    "limits.minDashPeriod must be a finite number >= 0",
                ));
            }
        }
    }
    if let Some(timeout) = get(&value, "timeoutMs") {
        match timeout.as_f64() {
            Some(ms) if ms.is_finite() && ms >= 0.0 => {
                limits = limits.timeout(std::time::Duration::from_secs_f64(ms / 1000.0));
            }
            _ => return Err(argument("limits.timeoutMs must be a finite number >= 0")),
        }
    }
    Ok(limits)
}

/// The options an `OpenOptions` object describes.
pub(crate) fn open_options(value: Option<JsValue>) -> Result<OpenOptions, JsValue> {
    let mut options = OpenOptions::default();
    let Some(value) = value.filter(JsValue::is_object) else {
        return Ok(options);
    };
    if let Some(refuse) = get(&value, "refuseEncrypted") {
        options = options.refuse_encrypted(refuse.is_truthy());
    }
    if let Some(password) = get(&value, "password") {
        options = options.password(
            password
                .as_string()
                .ok_or_else(|| argument("password must be a string"))?,
        );
    }
    if let Some(range) = get(&value, "pageCount") {
        let bounds: Vec<f64> = Array::from(&range)
            .iter()
            .filter_map(|v| v.as_f64())
            .collect();
        match bounds[..] {
            [least, most]
                if least.fract() == 0.0 && most.fract() == 0.0 && 0.0 <= least && least <= most =>
            {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                {
                    options = options.page_count(least as usize..=most as usize);
                }
            }
            _ => return Err(argument("pageCount must be [least, most], whole numbers")),
        }
    }
    Ok(options.limits(limits(get(&value, "limits"))?))
}
