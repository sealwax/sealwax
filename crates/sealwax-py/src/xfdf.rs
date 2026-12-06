//! XFDF: the marks of a signing page applied to a document, and written from what a caller gives.

use std::collections::HashMap;

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict};

use crate::document::Document;
use crate::errors::{XfdfError, run};
use crate::flatten::flattened_dict;
use crate::limits::{Limits, options};

/// The fonts free texts are drawn with.
fn text_fonts(
    fonts: Option<HashMap<String, Vec<u8>>>,
    default_font: Option<Vec<u8>>,
) -> pdf::annots::TextFonts {
    let mut set = pdf::annots::TextFonts::new();
    for (name, program) in fonts.unwrap_or_default() {
        set = set.named(name, program);
    }
    match default_font {
        Some(program) => set.default_font(program),
        None => set,
    }
}

fn applied_dict<'py>(
    py: Python<'py>,
    applied: &pdf::annots::Applied,
) -> PyResult<Bound<'py, PyDict>> {
    let dict = PyDict::new(py);
    dict.set_item("pictures", applied.pictures)?;
    dict.set_item("texts", applied.texts)?;
    dict.set_item("inks", applied.inks)?;
    dict.set_item("characters_replaced", applied.characters_replaced)?;
    dict.set_item("deletions_ignored", applied.deletions_ignored)?;
    dict.set_item("annotations_removed", applied.annotations_removed)?;
    dict.set_item("pages", applied.pages.clone())?;
    match &applied.flattened {
        Some(flattened) => dict.set_item("flattened", flattened_dict(py, flattened)?)?,
        None => dict.set_item("flattened", py.None())?,
    }
    Ok(dict)
}

/// `pdf_content` with a signing page's XFDF applied (what it has flattened first when
/// `flatten` is set, taken out first when `remove_annotations` is; either way the form goes with
/// its signature permissions and validation data).
#[pyfunction]
#[pyo3(signature = (
    pdf_content, xfdf_data, *, flatten=true, remove_annotations=false, fonts=None,
    default_font=None, limits=None
))]
#[allow(clippy::too_many_arguments)]
fn apply_xfdf_bytes<'py>(
    py: Python<'py>,
    pdf_content: Vec<u8>,
    xfdf_data: String,
    flatten: bool,
    remove_annotations: bool,
    fonts: Option<HashMap<String, Vec<u8>>>,
    default_font: Option<Vec<u8>>,
    limits: Option<PyRef<'_, Limits>>,
) -> PyResult<Bound<'py, PyBytes>> {
    let options = options(None, None, limits.as_deref());
    let apply = pdf::annots::ApplyOptions::new()
        .flatten(flatten)
        .remove_annotations(remove_annotations)
        .fonts(text_fonts(fonts, default_font));
    let saved = run(py, || {
        let mut doc = pdf::Document::open(pdf_content, &options)?;
        pdf::annots::apply_xfdf_with(&mut doc, &xfdf_data, &apply, |_| None)?;
        Ok(doc.save(&pdf::SaveOptions::default())?)
    })?;
    Ok(PyBytes::new(py, &saved))
}

/// The XFDF a signing page sends for the annotations it added, exactly what `apply_xfdf` reads
/// and draws, read back before it is returned. Each mark is a dict: `kind` ("stamp", "freetext"
/// or "ink"; a drawing gives `strokes`, lists of `(x, y)`, its `color` and `width` instead of a
/// `rect`), `page_index` (from 0), `rect` `(x1, y1, x2, y2)` in PDF user space (the page
/// unrotated, y upward), `rotation` (0, 90, 180 or 270: the page's rotation, for a mark upright
/// on a turned page; 0 by default), `name` (the annotation's id), `custom_data` (a dict of
/// strings: `fieldId` names the field); a stamp's `png` (bytes); a free text's `text`, `size`
/// (12 by default), `color` `(r, g, b)` from 0 to 1 (black by default), `align` ("left",
/// "center", "right"), `vertical_align` ("top", "center", "bottom") and `font` ("Helvetica" by
/// default). `deleted` lists the annotations deleted, as `(page_index, name)`. `XfdfError` for a
/// mark that cannot be written; `ValueError` for a missing or bad entry.
#[pyfunction]
#[pyo3(signature = (marks, *, deleted = None))]
fn xfdf_for(
    marks: Vec<Bound<'_, PyDict>>,
    deleted: Option<Vec<(usize, String)>>,
) -> PyResult<String> {
    let written = marks
        .iter()
        .enumerate()
        .map(|(index, mark)| new_mark(mark, index + 1))
        .collect::<PyResult<Vec<_>>>()?;
    pdf::annots::xfdf::write_command(&written, &deleted.unwrap_or_default())
        .map_err(|error| XfdfError::new_err(error.to_string()))
}

#[expect(clippy::too_many_lines)]
fn new_mark(mark: &Bound<'_, PyDict>, position: usize) -> PyResult<pdf::annots::xfdf::NewMark> {
    use pdf::annots::xfdf::{Align, NewInk, NewMark, NewPicture, NewText, VerticalAlign};
    let bad =
        |key: &str| PyValueError::new_err(format!("mark {position}: {key} is missing or bad"));
    let required = |key: &str| mark.get_item(key)?.ok_or_else(|| bad(key));
    let optional = |key: &str| -> PyResult<Option<Bound<'_, PyAny>>> {
        Ok(mark.get_item(key)?.filter(|value| !value.is_none()))
    };
    let kind: String = required("kind")?.extract().map_err(|_| bad("kind"))?;
    let page_index: usize = required("page_index")?
        .extract()
        .map_err(|_| bad("page_index"))?;
    let rect = || -> PyResult<pdf::Rect> {
        let (x1, y1, x2, y2): (f64, f64, f64, f64) =
            required("rect")?.extract().map_err(|_| bad("rect"))?;
        Ok(pdf::Rect::from_corners(x1, y1, x2, y2))
    };
    let rotation: u16 = match optional("rotation")? {
        Some(value) => value.extract().map_err(|_| bad("rotation"))?,
        None => 0,
    };
    let name: String = required("name")?.extract().map_err(|_| bad("name"))?;
    let mut custom_data = Vec::new();
    if let Some(value) = optional("custom_data")? {
        let dict = value.cast::<PyDict>().map_err(|_| bad("custom_data"))?;
        for (key, value) in dict.iter() {
            custom_data.push((
                key.extract().map_err(|_| bad("custom_data"))?,
                value.extract().map_err(|_| bad("custom_data"))?,
            ));
        }
    }
    match kind.as_str() {
        "ink" => {
            let strokes: Vec<Vec<(f64, f64)>> =
                required("strokes")?.extract().map_err(|_| bad("strokes"))?;
            let (r, g, b): (f64, f64, f64) = match optional("color")? {
                Some(value) => value.extract().map_err(|_| bad("color"))?,
                None => (0.0, 0.0, 0.0),
            };
            let width: f64 = match optional("width")? {
                Some(value) => value.extract().map_err(|_| bad("width"))?,
                None => 1.0,
            };
            Ok(NewMark::Ink(NewInk {
                page_index,
                strokes: strokes
                    .into_iter()
                    .map(|stroke| stroke.into_iter().map(|(x, y)| [x, y]).collect())
                    .collect(),
                color: [r, g, b],
                width,
                name,
                custom_data,
            }))
        }
        "stamp" => Ok(NewMark::Picture(NewPicture {
            page_index,
            rect: rect()?,
            rotation,
            png: required("png")?.extract().map_err(|_| bad("png"))?,
            name,
            custom_data,
        })),
        "freetext" => {
            let text: String = required("text")?.extract().map_err(|_| bad("text"))?;
            let size: f64 = match optional("size")? {
                Some(value) => value.extract().map_err(|_| bad("size"))?,
                None => 12.0,
            };
            let (r, g, b): (f64, f64, f64) = match optional("color")? {
                Some(value) => value.extract().map_err(|_| bad("color"))?,
                None => (0.0, 0.0, 0.0),
            };
            let word = |key: &str, default: &str| -> PyResult<String> {
                match optional(key)? {
                    Some(value) => value.extract().map_err(|_| bad(key)),
                    None => Ok(default.to_owned()),
                }
            };
            let align = match word("align", "left")?.as_str() {
                "left" => Align::Left,
                "center" => Align::Center,
                "right" => Align::Right,
                _ => return Err(bad("align")),
            };
            let vertical = match word("vertical_align", "top")?.as_str() {
                "top" => VerticalAlign::Top,
                "center" => VerticalAlign::Center,
                "bottom" => VerticalAlign::Bottom,
                _ => return Err(bad("vertical_align")),
            };
            Ok(NewMark::Text(NewText {
                page_index,
                rect: rect()?,
                rotation,
                contents: text,
                size,
                color: [r, g, b],
                align,
                vertical,
                font: word("font", "Helvetica")?,
                name,
                custom_data,
            }))
        }
        _ => Err(bad("kind")),
    }
}

#[pymethods]
impl Document {
    /// Apply the XFDF a signing page exported: flatten what the document has first when
    /// `flatten` is set, then draw the XFDF's pictures, texts and drawings. `remove_annotations` takes the
    /// document's own annotations (links but) and form out first, nothing of them painted. Either
    /// way the form goes with its signature permissions and validation data: when that takes
    /// signature data out, `save_incremental()` is refused from then on.
    /// Several XFDF apply one after the other. `pages` lists the pages that changed (from 0).
    /// `fonts` (`{"Caveat": bytes}`, by the font the XFDF names) and `default_font` (for every
    /// other) are TrueType or OpenType programs the free texts are drawn with, embedded: each
    /// character the font has drawn as it is; without them, Helvetica. `ValueError` for a font
    /// that is no program sealwax can embed. Raises XfdfError for an XFDF outside a signing page's subset, or a
    /// mark that cannot be placed; nothing is changed then.
    #[pyo3(signature = (xfdf, *, flatten=true, remove_annotations=false, fonts=None, default_font=None))]
    fn apply_xfdf<'py>(
        &mut self,
        py: Python<'py>,
        xfdf: String,
        flatten: bool,
        remove_annotations: bool,
        fonts: Option<HashMap<String, Vec<u8>>>,
        default_font: Option<Vec<u8>>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let inner = &mut self.inner;
        let options = pdf::annots::ApplyOptions::new()
            .flatten(flatten)
            .remove_annotations(remove_annotations)
            .fonts(text_fonts(fonts, default_font));
        let applied = run(py, || {
            Ok(pdf::annots::apply_xfdf_with(
                inner,
                &xfdf,
                &options,
                |_| None,
            )?)
        })?;
        applied_dict(py, &applied)
    }
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(apply_xfdf_bytes, m)?)?;
    m.add_function(wrap_pyfunction!(xfdf_for, m)?)?;
    Ok(())
}
