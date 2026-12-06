//! Form fields created, the size of a field's text set, and signature fields taken out.

use js_sys::Array;
use wasm_bindgen::prelude::*;

use crate::document::Document;
use crate::errors::{annots_error, argument};
use crate::values::get;

#[wasm_bindgen]
impl Document {
    /// Create a field: `kind` "text", "date" (a text field carrying Acrobat's `yyyy-mm-dd` date
    /// actions) or "checkbox" (states `Yes` and `Off`), named `name` (not empty, no period), on
    /// page `pageIndex` (from 0) at `rect` ([x1, y1, x2, y2]) on the page as it shows: turned by
    /// its rotation, from the top-left corner of its crop box, y down, in points. It gets a gray
    /// border one point wide and no background, and turns with the page so that its text reads
    /// upright. `fontSize` (1 to 1000 points) fixes the size of a text or date field's text;
    /// without it the size is fitted to the field (`0 Tf`), and some viewers (PDFium among
    /// them) do not keep a value typed into such a field. A check box's mark is always fitted. The form is created if the document has none.
    ///
    /// # Errors
    /// A `FieldNameTakenError` when the form already has a field of that name; a `RangeError`
    /// for a bad kind, name, page, rectangle or font size; a `PdfError` (a `PdfLimitError`) for a
    /// field tree deeper than 32 levels, of more than 100,000 nodes, or whose full names take
    /// more than 16 MiB.
    #[wasm_bindgen(js_name = addField)]
    pub fn add_field(
        &mut self,
        #[wasm_bindgen(
            unchecked_param_type = "{ name: string; kind: \"text\" | \"date\" | \"checkbox\"; pageIndex: number; rect: Box; required?: boolean; fontSize?: number }"
        )]
        field: JsValue,
    ) -> Result<(), JsValue> {
        let name = get(&field, "name")
            .and_then(|v| v.as_string())
            .ok_or_else(|| argument("name must be a string"))?;
        let kind = match get(&field, "kind").and_then(|v| v.as_string()).as_deref() {
            Some("text") => sealwax_annots::NewFieldKind::Text,
            Some("date") => sealwax_annots::NewFieldKind::Date,
            Some("checkbox") => sealwax_annots::NewFieldKind::CheckBox,
            _ => return Err(argument("kind must be \"text\", \"date\" or \"checkbox\"")),
        };
        let page = get(&field, "pageIndex")
            .and_then(|v| v.as_f64())
            .filter(|n| n.is_finite() && *n >= 0.0 && n.fract() == 0.0)
            .ok_or_else(|| argument("pageIndex must be a whole number"))?;
        let rect: Vec<f64> = get(&field, "rect")
            .map(|r| Array::from(&r).iter().filter_map(|v| v.as_f64()).collect())
            .unwrap_or_default();
        let [x1, y1, x2, y2] = rect[..] else {
            return Err(argument("rect must be [x1, y1, x2, y2]"));
        };
        let required = get(&field, "required").is_some_and(|v| v.is_truthy());
        let font_size = match get(&field, "fontSize") {
            None => None,
            Some(size) => Some(
                size.as_f64()
                    .ok_or_else(|| argument("fontSize must be a number"))?,
            ),
        };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let new = sealwax_annots::NewField::new(&name, kind, page as usize, [x1, y1, x2, y2])
            .required(required)
            .font_size(font_size);
        sealwax_annots::add_field(&mut self.inner, &new)
            .map(|_| ())
            .map_err(|error| annots_error(&error))
    }

    /// Give the field named `name` (its full name) another widget on page `pageIndex` (from 0),
    /// at `rect` on the page as it shows (as `addField` takes it): the same field shown twice, on
    /// one page or two, one value for both. The field keeps its kind, flags, value, maximum
    /// length, label and choices; the widget takes the look of its first one, turned with its
    /// own page.
    ///
    /// # Errors
    /// A `RangeError` when no widget belongs to a field of that name, for a field that is no
    /// text field, combo box, list box or check box, a page the document does not have, or a
    /// rectangle without area.
    #[wasm_bindgen(js_name = addWidget)]
    pub fn add_widget(
        &mut self,
        name: &str,
        page_index: usize,
        #[wasm_bindgen(unchecked_param_type = "Box")] rect: Array,
    ) -> Result<(), JsValue> {
        let numbers: Vec<f64> = rect.iter().filter_map(|v| v.as_f64()).collect();
        let [x1, y1, x2, y2] = numbers[..] else {
            return Err(argument("rect must be [x1, y1, x2, y2]"));
        };
        sealwax_annots::add_widget(&mut self.inner, name, page_index, [x1, y1, x2, y2])
            .map(|_| ())
            .map_err(|error| annots_error(&error))
    }

    /// Set the size of the text of the field named `name` (its full name) to `size` points (1 to
    /// 1000); 0 lets a viewer fit the text to each widget. The field is a text field, a combo
    /// box or a list box. Only the size changes in its default appearance (`/DA`): the font and
    /// the colour stay, a widget with a default appearance of its own follows, and the form's
    /// is left as it was. A default appearance that sets no font is given Helvetica before the
    /// colour it sets (black Helvetica when it says nothing). A field holding a value is drawn
    /// again at the new size, in Helvetica as `fillFields` draws it; an empty one keeps its
    /// appearance. `fields()` gives the size back as `fontSize`.
    ///
    /// # Errors
    /// A `RangeError` for a size out of range, when no widget belongs to a field of that name,
    /// or for a field of another kind (a button, a signature): nothing is written.
    #[wasm_bindgen(js_name = setFieldFontSize)]
    pub fn set_field_font_size(&mut self, name: &str, size: f64) -> Result<(), JsValue> {
        sealwax_annots::set_field_font_size(&mut self.inner, name, size)
            .map_err(|error| annots_error(&error))
    }

    /// Take out of the form the signature fields whose full name starts with `prefix`, signed or
    /// empty, with their widgets; the certification's lock (`/Perms /DocMDP`) when one of them
    /// set it; and, once no field is left signed, the validation data (`/DSS`) and the form's
    /// signature flags. Returns how many fields were taken out: 0 when none has such a name, the
    /// document then left as it was. An empty prefix takes every signature field out.
    ///
    /// The signatures taken out are still in the bytes the document was opened from: save it
    /// with `save()`, which writes only what is still reached; `saveIncremental()` is refused
    /// from then on. A signature of another name stays, but `save()` rewrites the bytes it
    /// signed: a verification then finds it changed. `/DSS` stays with it, with the certificates
    /// and revocation data gathered for those taken out, and so does a usage rights signature
    /// (`/Perms /UR3`), since the form stays; `flatten` takes both out with the form.
    ///
    /// # Errors
    /// A `PdfError` when the document cannot be read (a `PdfTimeoutError` past its deadline).
    #[wasm_bindgen(js_name = removeSignatures)]
    pub fn remove_signatures(&mut self, prefix: &str) -> Result<usize, JsValue> {
        sealwax_annots::remove_signatures(&mut self.inner, prefix)
            .map_err(|error| annots_error(&error))
    }
}
