//! Form fields created on a page: a text field, a date field, a check box, each with its
//! appearance drawn, placed where the page shows it. `widget` adds another widget to a field a
//! form has; `acroform` holds what both write into the form.

use std::collections::HashMap;

use sealwax_core::{Dict, Document, Name, ObjId, Object, encode_text_string};

use crate::acroform::{add_to_form, add_to_page, form_fonts, shown_to_user};
use crate::default_appearance;
use crate::draw::COMBO;
use crate::fields::fields;
use crate::fill::{FillValue, fill_fields};
use crate::flatten::turned_form_stream;
use crate::{Result, pdf};

/// A check box's default appearance: ZapfDingbats, whose `4` is the check mark.
const CHECK_APPEARANCE: &[u8] = b"/ZaDb 0 Tf 0 g";

/// The border of a field created: gray, one point wide, no background, so that a line printed
/// under the field still shows.
const BORDER_GRAY: f64 = 0.5;

/// What a field created is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum NewFieldKind {
    /// A text field.
    Text,
    /// A text field that takes a date, formatted `yyyy-mm-dd` by a reader that runs the
    /// Acrobat date actions it carries.
    Date,
    /// A check box, whose states are `/Yes` and `/Off`.
    CheckBox,
    /// A drop-down list of [`NewField::choices`] (a combo box), none chosen.
    ComboBox,
    /// A signature field, not signed.
    Signature,
}

/// A field to create ([`add_field`]).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct NewField {
    /// Its name: not empty, without a period (a period separates the parts of a full name).
    pub name: String,
    /// Text, date or check box.
    pub kind: NewFieldKind,
    /// The page, from 0.
    pub page_index: usize,
    /// `[x1, y1, x2, y2]` on the page as it shows: turned by its rotation, from the top-left
    /// corner of its crop box, y down, in points.
    pub rect: [f64; 4],
    /// The field must be filled (`Required`).
    pub required: bool,
    /// The size of a text or date field's text, in points; `None`, the size fitted to the field
    /// (`0 Tf`). Some readers do not keep a value typed into a field whose size is fitted. A
    /// check box's mark is always fitted.
    pub font_size: Option<f64>,
    /// A combo box's options, in order: the value each exports, and what it shows (`/Opt`).
    pub choices: Vec<(String, String)>,
    /// The name shown to users (`/TU`), for any kind.
    pub label: Option<String>,
    /// The most characters a text or date field takes (`/MaxLen`).
    pub max_length: Option<u32>,
}

impl NewField {
    /// A field of `kind` named `name`, at `rect` of page `page_index` as it shows, not required.
    #[must_use]
    pub fn new(name: &str, kind: NewFieldKind, page_index: usize, rect: [f64; 4]) -> Self {
        Self {
            name: name.to_owned(),
            kind,
            page_index,
            rect,
            required: false,
            font_size: None,
            choices: Vec::new(),
            label: None,
            max_length: None,
        }
    }

    /// Required or not.
    #[must_use]
    pub fn required(mut self, required: bool) -> Self {
        self.required = required;
        self
    }

    /// The size of its text, in points ([`NewField::font_size`]); `None` fits it to the field.
    #[must_use]
    pub fn font_size(mut self, size: Option<f64>) -> Self {
        self.font_size = size;
        self
    }

    /// A combo box's options: the value each exports, and what it shows.
    #[must_use]
    pub fn choices(mut self, choices: Vec<(String, String)>) -> Self {
        self.choices = choices;
        self
    }

    /// The name shown to users (`/TU`).
    #[must_use]
    pub fn label(mut self, label: Option<String>) -> Self {
        self.label = label;
        self
    }

    /// The most characters a text or date field takes (`/MaxLen`).
    #[must_use]
    pub fn max_length(mut self, max_length: Option<u32>) -> Self {
        self.max_length = max_length;
        self
    }
}

/// The font sizes a field takes, in points, when it is created or its size set. Setting the size
/// of a field also takes 0, for a text a viewer fits to the widget; creating one does not (leave
/// the size out).
pub const FIELD_FONT_SIZES: std::ops::RangeInclusive<f64> = 1.0..=1000.0;

/// Whether the form has a field named `name`, or fields under it: on the pages, or in its field
/// tree.
fn name_taken(doc: &Document, name: &str) -> Result<bool> {
    let mut names: Vec<String> = fields(doc, None)?.into_iter().map(|f| f.name).collect();
    names.extend(
        doc.field_nodes()?
            .into_iter()
            .filter(|node| !node.name.is_empty())
            .map(|node| node.name),
    );
    Ok(names.iter().any(|existing| {
        *existing == name
            || existing
                .strip_prefix(name)
                .is_some_and(|rest| rest.starts_with('.'))
    }))
}

/// Create a field on its page: a widget with its appearance (a gray border, one point wide, no
/// background; a check box's check mark), at the place `field.rect` gives on the page as it
/// shows (its rotation applied, its crop box's top-left corner the origin), turned with the
/// page so that its text reads upright there (`/MK /R`). The form is created if the document has
/// none, with a default appearance and its fonts; the fields it has are left as they are.
/// Returns the widget.
///
/// # Errors
/// [`sealwax_core::Error::FieldNameTaken`] when the form already has a field of that name (or
/// fields under it); [`sealwax_core::Error::InvalidArgument`] for an empty name or one with a
/// period, a page the document does not have, a rectangle without area, a font size outside
/// [`FIELD_FONT_SIZES`], a combo box without options (or options for another kind), or a
/// maximum length of 0 or for a field other than a text or date one;
/// [`sealwax_core::Error::LimitExceeded`] for a field tree deeper than 32 levels, of more than
/// 100,000 nodes, or whose full names take more than 16 MiB.
#[expect(clippy::too_many_lines)]
pub fn add_field(doc: &mut Document, field: &NewField) -> Result<ObjId> {
    if field.name.is_empty() || field.name.contains('.') {
        return Err(sealwax_core::Error::InvalidArgument { what: "field name" }.into());
    }
    if (field.kind == NewFieldKind::ComboBox) == field.choices.is_empty() {
        return Err(sealwax_core::Error::InvalidArgument { what: "choices" }.into());
    }
    let texts = matches!(field.kind, NewFieldKind::Text | NewFieldKind::Date);
    if field.max_length.is_some_and(|length| length == 0 || !texts) {
        return Err(sealwax_core::Error::InvalidArgument { what: "max length" }.into());
    }
    let text_appearance = match field.font_size {
        None => default_appearance::helvetica(0.0),
        Some(size) if FIELD_FONT_SIZES.contains(&size) => default_appearance::helvetica(size),
        Some(_) => return Err(sealwax_core::Error::InvalidArgument { what: "font size" }.into()),
    };
    if name_taken(doc, &field.name)? {
        return Err(sealwax_core::Error::FieldNameTaken.into());
    }
    let Some(Some(page)) = doc.page_ids().get(field.page_index).copied() else {
        return Err(sealwax_core::Error::InvalidArgument { what: "page index" }.into());
    };
    let geometry = doc.geometry()[field.page_index];
    let rect = shown_to_user(field.rect, geometry.crop_box, geometry.rotation).ok_or(
        sealwax_core::Error::InvalidArgument {
            what: "field rectangle",
        },
    )?;
    let fonts = form_fonts(doc)?;
    let turns = i64::from(geometry.rotation.degrees() / 90);
    let mut widget = Dict::new();
    widget.insert("Type", Name::from("Annot"));
    widget.insert("Subtype", Name::from("Widget"));
    widget.insert("T", Object::String(encode_text_string(&field.name)));
    widget.insert("Rect", pdf::numbers(&[rect.x1, rect.y1, rect.x2, rect.y2]));
    widget.insert("P", Object::Ref(page));
    // Printed.
    widget.insert("F", 4_i64);
    if let Some(label) = &field.label {
        widget.insert("TU", Object::String(encode_text_string(label)));
    }
    let mut flags = if field.required { 2_i64 } else { 0 };
    let mut characteristics = Dict::new();
    characteristics.insert("BC", pdf::numbers(&[BORDER_GRAY; 3]));
    if turns != 0 {
        characteristics.insert("R", turns * 90);
    }
    let mut border = Dict::new();
    border.insert("W", 1_i64);
    border.insert("S", Name::from("S"));
    widget.insert("BS", border);
    let (mut width, mut height) = (rect.x2 - rect.x1, rect.y2 - rect.y1);
    if turns % 2 == 1 {
        (width, height) = (height, width);
    }
    match field.kind {
        NewFieldKind::Text | NewFieldKind::Date => {
            widget.insert("FT", Name::from("Tx"));
            widget.insert("DA", Object::String(text_appearance));
            if field.kind == NewFieldKind::Date {
                widget.insert("AA", date_actions());
            }
            if let Some(length) = field.max_length {
                widget.insert("MaxLen", i64::from(length));
            }
            widget.insert("MK", characteristics);
        }
        NewFieldKind::ComboBox => {
            widget.insert("FT", Name::from("Ch"));
            flags |= COMBO;
            widget.insert("DA", Object::String(text_appearance));
            let options: Vec<Object> = field
                .choices
                .iter()
                .map(|(export, shown)| {
                    if export == shown {
                        Object::String(encode_text_string(shown))
                    } else {
                        Object::Array(vec![
                            Object::String(encode_text_string(export)),
                            Object::String(encode_text_string(shown)),
                        ])
                    }
                })
                .collect();
            widget.insert("Opt", options);
            widget.insert("MK", characteristics);
        }
        NewFieldKind::Signature => {
            widget.insert("FT", Name::from("Sig"));
            widget.insert("MK", characteristics);
            // Its border only, until it is signed.
            let border = doc.add_object(turned_form_stream(
                &check_box(width, height, false),
                width,
                height,
                Dict::new(),
                turns,
            ))?;
            let mut appearances = Dict::new();
            appearances.insert("N", Object::Ref(border));
            widget.insert("AP", appearances);
        }
        NewFieldKind::CheckBox => {
            widget.insert("FT", Name::from("Btn"));
            widget.insert("DA", Object::String(CHECK_APPEARANCE.to_vec()));
            characteristics.insert("CA", Object::String(b"4".to_vec()));
            widget.insert("MK", characteristics);
            widget.insert("V", Name::from("Off"));
            widget.insert("AS", Name::from("Off"));
            let mut resources = Dict::new();
            let mut font = Dict::new();
            font.insert("ZaDb", Object::Ref(fonts.check));
            resources.insert("Font", font);
            let off = doc.add_object(turned_form_stream(
                &check_box(width, height, false),
                width,
                height,
                resources.clone(),
                turns,
            ))?;
            let on = doc.add_object(turned_form_stream(
                &check_box(width, height, true),
                width,
                height,
                resources,
                turns,
            ))?;
            let mut states = Dict::new();
            states.insert("Yes", Object::Ref(on));
            states.insert("Off", Object::Ref(off));
            let mut appearances = Dict::new();
            appearances.insert("N", states);
            widget.insert("AP", appearances);
        }
    }
    if flags != 0 {
        widget.insert("Ff", flags);
    }
    let id = doc.add_object(Object::Dict(widget))?;
    add_to_form(doc, id)?;
    add_to_page(doc, page, id)?;
    if !matches!(field.kind, NewFieldKind::CheckBox | NewFieldKind::Signature) {
        // The empty appearance, drawn as filling draws it: its border, turned with the page.
        let values = HashMap::from([(field.name.clone(), FillValue::Text(String::new()))]);
        fill_fields(doc, &values)?;
        // A combo box drawn empty has no option chosen: no value.
        if field.kind == NewFieldKind::ComboBox
            && let Some(Object::Dict(mut widget)) = doc.object(id)?
        {
            widget.remove(b"V");
            doc.set_object(id, Object::Dict(widget));
        }
    }
    Ok(id)
}

/// The Acrobat actions that keep a date as `yyyy-mm-dd`: formatting it, and checking what is
/// typed.
fn date_actions() -> Dict {
    let action = |script: &str| -> Object {
        let mut action = Dict::new();
        action.insert("S", Name::from("JavaScript"));
        action.insert("JS", Object::String(script.as_bytes().to_vec()));
        Object::Dict(action)
    };
    let mut actions = Dict::new();
    actions.insert("F", action("AFDate_FormatEx(\"yyyy-mm-dd\");"));
    actions.insert("K", action("AFDate_KeystrokeEx(\"yyyy-mm-dd\");"));
    actions
}

/// A check box's appearance: its border, with the check mark when `checked`.
pub(crate) fn check_box(width: f64, height: f64, checked: bool) -> Vec<u8> {
    let mut drawing = format!(
        "q {BORDER_GRAY} G 1 w 0.5 0.5 {} {} re S Q",
        width - 1.0,
        height - 1.0
    );
    if checked {
        // ZapfDingbats' check mark is 0.846 em wide, 0.692 em above the baseline.
        let size = (width.min(height) * 0.8).max(1.0);
        let x = (width - 0.846 * size) / 2.0;
        let y = (height - 0.692 * size) / 2.0;
        drawing.push_str(&format!(
            " q BT 0 g /ZaDb {size:.2} Tf {x:.2} {y:.2} Td (4) Tj ET Q"
        ));
    }
    drawing.into_bytes()
}
