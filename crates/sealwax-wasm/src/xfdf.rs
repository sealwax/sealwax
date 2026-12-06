//! XFDF: the marks of a signing page applied to a document, and written from what a caller gives.

use js_sys::{Array, Object, Uint8Array};
use sealwax_annots::{ApplyOptions, apply_xfdf_with};
use sealwax_core::Rect;
use wasm_bindgen::prelude::*;

use crate::document::Document;
use crate::errors::{annots_error, argument, make_error};
use crate::flatten::flattened;
use crate::values::{count, get, set};

/// The XFDF a signing page sends for the fields it signed (`marks`, in order), exactly what
/// `applyXfdf` reads and draws, here and on a server running sealwax: read back before it is
/// returned. `deleted` lists the annotations it deletes, as `[pageIndex, name]`.
///
/// # Errors
/// An `XfdfError` for a mark that cannot be written (a rotation other than a quarter turn, an
/// empty rectangle, a picture that is not a PNG, a name refused); a `RangeError` for a missing or
/// bad entry.
#[wasm_bindgen(js_name = xfdfFor)]
#[expect(clippy::too_many_lines)]
pub fn xfdf_for(
    #[wasm_bindgen(unchecked_param_type = "SignedMark[]")] marks: JsValue,
    #[wasm_bindgen(unchecked_optional_param_type = "{ deleted?: [number, string][] }")]
    options: Option<JsValue>,
) -> Result<String, JsValue> {
    use sealwax_annots::xfdf::{Align, NewInk, NewMark, NewPicture, NewText, VerticalAlign};
    if !Array::is_array(&marks) {
        return Err(argument("marks must be an array"));
    }
    let numbers_of = |value: &JsValue| -> Option<Vec<f64>> {
        if !Array::is_array(value) {
            return None;
        }
        Array::from(value).iter().map(|v| v.as_f64()).collect()
    };
    let whole = |value: Option<JsValue>, max: f64| -> Option<f64> {
        value
            .and_then(|v| v.as_f64())
            .filter(|n| n.is_finite() && n.fract() == 0.0 && (0.0..=max).contains(n))
    };
    let mut written = Vec::new();
    for (index, mark) in Array::from(&marks).iter().enumerate() {
        let position = index + 1;
        let bad = |key: &str| argument(&format!("mark {position}: {key} is missing or bad"));
        let field = |key: &str| get(&mark, key);
        let text_of = |key: &str| field(key).and_then(|v| v.as_string());
        let kind = text_of("kind").ok_or_else(|| bad("kind"))?;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let page_index = whole(field("pageIndex"), f64::from(u32::MAX))
            .ok_or_else(|| bad("pageIndex"))? as usize;
        let rect = || -> Result<Rect, JsValue> {
            let [x1, y1, x2, y2] = field("rect")
                .and_then(|r| numbers_of(&r))
                .and_then(|n| <[f64; 4]>::try_from(n).ok())
                .ok_or_else(|| bad("rect"))?;
            Ok(Rect::from_corners(x1, y1, x2, y2))
        };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let rotation = match field("rotation") {
            None => 0,
            some => whole(some, 359.0).ok_or_else(|| bad("rotation"))? as u16,
        };
        let name = text_of("name").ok_or_else(|| bad("name"))?;
        let mut custom_data = Vec::new();
        if let Some(data) = field("customData") {
            if !data.is_object() {
                return Err(bad("customData"));
            }
            for entry in Object::entries(&Object::from(data)).iter() {
                let pair = Array::from(&entry);
                match (pair.get(0).as_string(), pair.get(1).as_string()) {
                    (Some(key), Some(value)) => custom_data.push((key, value)),
                    _ => return Err(bad("customData")),
                }
            }
        }
        written.push(match kind.as_str() {
            "ink" => {
                let list = field("strokes")
                    .filter(Array::is_array)
                    .ok_or_else(|| bad("strokes"))?;
                let mut strokes = Vec::new();
                for stroke in Array::from(&list).iter() {
                    if !Array::is_array(&stroke) {
                        return Err(bad("strokes"));
                    }
                    let mut points = Vec::new();
                    for point in Array::from(&stroke).iter() {
                        let [x, y] = numbers_of(&point)
                            .and_then(|n| <[f64; 2]>::try_from(n).ok())
                            .ok_or_else(|| bad("strokes"))?;
                        points.push([x, y]);
                    }
                    strokes.push(points);
                }
                let color = match field("color") {
                    None => [0.0; 3],
                    Some(v) => numbers_of(&v)
                        .and_then(|n| <[f64; 3]>::try_from(n).ok())
                        .ok_or_else(|| bad("color"))?,
                };
                let width = match field("width") {
                    None => 1.0,
                    Some(v) => v.as_f64().ok_or_else(|| bad("width"))?,
                };
                NewMark::Ink(NewInk {
                    page_index,
                    strokes,
                    color,
                    width,
                    name,
                    custom_data,
                })
            }
            "stamp" => {
                let png = field("png")
                    .filter(|v| v.is_instance_of::<Uint8Array>())
                    .ok_or_else(|| bad("png"))?;
                NewMark::Picture(NewPicture {
                    page_index,
                    rect: rect()?,
                    rotation,
                    png: Uint8Array::from(png).to_vec(),
                    name,
                    custom_data,
                })
            }
            "freetext" => {
                let contents = text_of("text").ok_or_else(|| bad("text"))?;
                let size = match field("size") {
                    None => 12.0,
                    Some(v) => v.as_f64().ok_or_else(|| bad("size"))?,
                };
                let color = match field("color") {
                    None => [0.0; 3],
                    Some(v) => numbers_of(&v)
                        .and_then(|n| <[f64; 3]>::try_from(n).ok())
                        .ok_or_else(|| bad("color"))?,
                };
                let align = match text_of("align").as_deref() {
                    None | Some("left") => Align::Left,
                    Some("center") => Align::Center,
                    Some("right") => Align::Right,
                    Some(_) => return Err(bad("align")),
                };
                let vertical = match text_of("verticalAlign").as_deref() {
                    None | Some("top") => VerticalAlign::Top,
                    Some("center") => VerticalAlign::Center,
                    Some("bottom") => VerticalAlign::Bottom,
                    Some(_) => return Err(bad("verticalAlign")),
                };
                NewMark::Text(NewText {
                    page_index,
                    rect: rect()?,
                    rotation,
                    contents,
                    size,
                    color,
                    align,
                    vertical,
                    font: text_of("font").unwrap_or_else(|| "Helvetica".to_owned()),
                    name,
                    custom_data,
                })
            }
            _ => return Err(bad("kind")),
        });
    }
    let mut deleted = Vec::new();
    if let Some(list) = options.as_ref().and_then(|o| get(o, "deleted")) {
        if !Array::is_array(&list) {
            return Err(argument("deleted must be [pageIndex, name][]"));
        }
        for entry in Array::from(&list).iter() {
            let pair = Array::from(&entry);
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            match (
                whole(Some(pair.get(0)), f64::from(u32::MAX)),
                pair.get(1).as_string(),
            ) {
                (Some(page), Some(name)) if Array::is_array(&entry) => {
                    deleted.push((page as usize, name))
                }
                _ => return Err(argument("deleted must be [pageIndex, name][]")),
            }
        }
    }
    sealwax_annots::xfdf::write_command(&written, &deleted)
        .map_err(|error| make_error("xfdf", &error.to_string(), None))
}

#[wasm_bindgen]
impl Document {
    /// Apply the XFDF a signing page exported (its `<add>`: PNG stamps, free texts and drawings), drawn
    /// into the pages over what the document has: flattened first (`flatten`, true unless said
    /// otherwise), or taken out (`removeAnnotations`). Either way the form goes with its signature
    /// permissions and validation data: when that takes signature data out, `saveIncremental()`
    /// is refused from then on. Several XFDF apply one after the other, one per signed field.
    /// `pages` says which pages to render again.
    ///
    /// # Errors
    /// An `XfdfError` for an XFDF outside a signing page's subset or a mark that cannot be
    /// placed, a `PdfError` otherwise; nothing is changed then.
    #[wasm_bindgen(js_name = applyXfdf, unchecked_return_type = "Applied")]
    pub fn apply_xfdf(
        &mut self,
        xfdf: &str,
        #[wasm_bindgen(unchecked_optional_param_type = "ApplyXfdfOptions")] options: Option<
            JsValue,
        >,
    ) -> Result<Object, JsValue> {
        let flag = |key: &str| {
            options
                .as_ref()
                .and_then(|o| get(o, key))
                .map(|v| v.is_truthy())
        };
        let mut fonts = sealwax_annots::TextFonts::new();
        if let Some(named) = options.as_ref().and_then(|o| get(o, "fonts")) {
            if !named.is_object() {
                return Err(argument("fonts must be { name: Uint8Array }"));
            }
            for entry in Object::entries(&Object::from(named)).iter() {
                let pair = Array::from(&entry);
                match (pair.get(0).as_string(), pair.get(1)) {
                    (Some(name), program) if program.is_instance_of::<Uint8Array>() => {
                        fonts = fonts.named(name, Uint8Array::from(program).to_vec());
                    }
                    _ => return Err(argument("fonts must be { name: Uint8Array }")),
                }
            }
        }
        if let Some(program) = options.as_ref().and_then(|o| get(o, "defaultFont")) {
            if !program.is_instance_of::<Uint8Array>() {
                return Err(argument("defaultFont must be a Uint8Array"));
            }
            fonts = fonts.default_font(Uint8Array::from(program).to_vec());
        }
        let apply = ApplyOptions::new()
            .flatten(flag("flatten").unwrap_or(true))
            .remove_annotations(flag("removeAnnotations").unwrap_or(false))
            .fonts(fonts);
        let applied = apply_xfdf_with(&mut self.inner, xfdf, &apply, |_| None)
            .map_err(|error| annots_error(&error))?;
        let object = Object::new();
        set(&object, "pictures", count(applied.pictures));
        set(&object, "texts", count(applied.texts));
        set(&object, "inks", count(applied.inks));
        set(
            &object,
            "charactersReplaced",
            count(applied.characters_replaced),
        );
        set(
            &object,
            "deletionsIgnored",
            count(applied.deletions_ignored),
        );
        set(
            &object,
            "annotationsRemoved",
            count(applied.annotations_removed),
        );
        set(
            &object,
            "pages",
            applied
                .pages
                .iter()
                .map(|page| count(*page))
                .collect::<Array>(),
        );
        match &applied.flattened {
            Some(report) => set(&object, "flattened", flattened(report)),
            None => set(&object, "flattened", JsValue::NULL),
        }
        Ok(object)
    }
}
