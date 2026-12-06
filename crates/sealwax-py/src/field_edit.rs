//! Form fields created, and the retouches of fields a form already has.

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;

use crate::document::Document;
use crate::errors::run;

#[pymethods]
impl Document {
    /// Create a field on page `page_index` (from 0): `kind` "text", "date" (a text field
    /// carrying Acrobat's `yyyy-mm-dd` date actions), "checkbox" (states `Yes` and `Off`),
    /// "combobox" (a drop-down list of `choices`, each a string or an (exported value, label)
    /// pair, none chosen) or "signature" (not signed), named `name` (not empty, no period), at
    /// `rect` (x1, y1, x2, y2) on the page as it shows: turned by its rotation, from the
    /// top-left corner of its crop box, y down, in points. It gets a gray border one point wide
    /// and no background, and turns with the page so that its text reads upright. `label` is the
    /// name shown to users (`/TU`); `max_length` the most characters a text or date field takes.
    /// `font_size` (1 to 1000 points) fixes the size of a text, date or combo box field's text;
    /// `None` fits it to the field (`0 Tf`), which some viewers (PDFium) do not keep a typed
    /// value in. A check box's mark is always fitted. The form is created if the document has
    /// none; the fields it has are left as they are. `FieldNameTakenError` when the form already
    /// has a field of that name; `ValueError` for a bad name, page, rectangle, font size, choices
    /// (none for a combo box, some for another kind) or maximum length (0, or for another kind);
    /// `PdfLimitError` for a field tree deeper than 32 levels, of more than 100,000 nodes, or
    /// whose full names take more than 16 MiB.
    #[pyo3(signature = (name, kind, page_index, rect, *, required=false, font_size=None, choices=None, label=None, max_length=None))]
    #[allow(clippy::too_many_arguments)]
    fn add_field(
        &mut self,
        py: Python<'_>,
        name: &str,
        kind: &str,
        page_index: usize,
        rect: (f64, f64, f64, f64),
        required: bool,
        font_size: Option<f64>,
        choices: Option<Vec<Bound<'_, PyAny>>>,
        label: Option<String>,
        max_length: Option<u32>,
    ) -> PyResult<()> {
        let kind = match kind {
            "text" => pdf::annots::NewFieldKind::Text,
            "date" => pdf::annots::NewFieldKind::Date,
            "checkbox" => pdf::annots::NewFieldKind::CheckBox,
            "combobox" => pdf::annots::NewFieldKind::ComboBox,
            "signature" => pdf::annots::NewFieldKind::Signature,
            _ => {
                return Err(PyValueError::new_err(
                    "kind must be \"text\", \"date\", \"checkbox\", \"combobox\" or \"signature\"",
                ));
            }
        };
        let mut options = Vec::new();
        for choice in choices.unwrap_or_default() {
            if let Ok(shown) = choice.extract::<String>() {
                options.push((shown.clone(), shown));
            } else if let Ok(pair) = choice.extract::<(String, String)>() {
                options.push(pair);
            } else {
                return Err(PyValueError::new_err(
                    "a choice is a string or an (exported value, label) pair",
                ));
            }
        }
        let field =
            pdf::annots::NewField::new(name, kind, page_index, [rect.0, rect.1, rect.2, rect.3])
                .required(required)
                .font_size(font_size)
                .choices(options)
                .label(label)
                .max_length(max_length);
        let inner = &mut self.inner;
        run(
            py,
            || Ok(pdf::annots::add_field(inner, &field).map(|_| ())?),
        )
    }

    /// Give the field named `name` (its full name) another widget on page `page_index`, at
    /// `rect` on the page as it shows (as `add_field` takes it): the same field shown twice, on
    /// one page or two, one value for both. The field keeps its kind, flags, value, maximum
    /// length, label and choices; the widget takes the look of its first one, turned with its own
    /// page. `ValueError` when no widget belongs to a field of that name, for a field that is no
    /// text field, combo box, list box or check box, a page the document does not have, or a
    /// rectangle without area.
    fn add_widget(
        &mut self,
        py: Python<'_>,
        name: &str,
        page_index: usize,
        rect: (f64, f64, f64, f64),
    ) -> PyResult<()> {
        let inner = &mut self.inner;
        run(py, || {
            Ok(
                pdf::annots::add_widget(inner, name, page_index, [rect.0, rect.1, rect.2, rect.3])
                    .map(|_| ())?,
            )
        })
    }

    /// Set the name shown to users (`/TU`) of the field named `name` (its full name), or remove
    /// it with None. `ValueError` when no widget belongs to a field of that name.
    fn set_field_label(
        &mut self,
        py: Python<'_>,
        name: &str,
        label: Option<String>,
    ) -> PyResult<()> {
        let inner = &mut self.inner;
        run(py, || {
            Ok(pdf::annots::set_field_label(inner, name, label.as_deref())?)
        })
    }

    /// Set the size of the text of the field named `name` (its full name) to `size` points (1
    /// to 1000); 0 lets a viewer fit the text to each widget. The field is a text field, a
    /// combo box or a list box. Only the size changes in its default appearance (`/DA`): the
    /// font and the colour stay, a widget with a default appearance of its own follows, and
    /// the form's is left as it was. A default appearance that sets no font is given Helvetica
    /// before the colour it sets (black Helvetica when it says nothing). A field holding a
    /// value is drawn again at the new size, in Helvetica as `fill_fields` draws it; an empty
    /// one keeps its appearance. `fields()` gives the size back as `font_size`. `ValueError`
    /// for a size out of range, when no widget belongs to a field of that name, or for a field
    /// of another kind (a button, a signature): nothing is written.
    fn set_field_font_size(&mut self, py: Python<'_>, name: &str, size: f64) -> PyResult<()> {
        let inner = &mut self.inner;
        run(py, || {
            Ok(pdf::annots::set_field_font_size(inner, name, size)?)
        })
    }

    /// Rename the state that checks the check box named `name` to `state`, a name given as its
    /// bytes (b"Fran\xe7ais" is written `/Fran#E7ais`): in its appearances, its widgets' state
    /// and its value when checked. `ValueError` when no check box has that name, or for a state
    /// that is empty or `Off`.
    fn rename_button_state(&mut self, py: Python<'_>, name: &str, state: Vec<u8>) -> PyResult<()> {
        let inner = &mut self.inner;
        run(py, || {
            Ok(pdf::annots::rename_button_state(inner, name, &state)?)
        })
    }

    /// Take away the appearances (`/AP`) of the widgets of the field named `name`, as in a
    /// document a reader must draw them for; returns the widgets that had some. `ValueError`
    /// when no widget belongs to a field of that name.
    fn remove_field_appearances(&mut self, py: Python<'_>, name: &str) -> PyResult<usize> {
        let inner = &mut self.inner;
        run(py, || {
            Ok(pdf::annots::remove_field_appearances(inner, name)?)
        })
    }

    /// Take out of the form the signature fields whose full name starts with `prefix`, signed
    /// or empty, with their widgets; the certification's lock (`/Perms /DocMDP`) when one of
    /// them set it; and, once no field is left signed, the validation data (`/DSS`) and the
    /// form's signature flags. Returns how many fields were taken out: 0 when none has such a
    /// name, the document then left as it was. An empty prefix takes every signature field out.
    ///
    /// The signatures taken out are still in the bytes the document was opened from: save it
    /// with `save()`, which writes only what is still reached; `save_incremental()` is refused
    /// from then on. A signature of another name stays, but `save()` rewrites the bytes it
    /// signed: `verify_signatures` then finds it broken, and `sign` refuses the document (unless
    /// `allow_broken_signatures`; a certification, which must come first, whatever). `/DSS`
    /// stays with it, with the certificates and revocation data gathered for those taken out,
    /// and so does a usage rights signature (`/Perms /UR3`), since the form stays; `flatten`
    /// takes both out with the form.
    fn remove_signatures(&mut self, py: Python<'_>, prefix: &str) -> PyResult<usize> {
        let inner = &mut self.inner;
        run(py, || Ok(pdf::annots::remove_signatures(inner, prefix)?))
    }
}
