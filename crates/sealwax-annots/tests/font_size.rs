//! The size of a field's text: read from its default appearance (`/DA`), and set on a field the
//! form already has.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashMap;

use sealwax_annots::{Error, FillValue, fields, fill_fields, set_field_font_size};
use sealwax_core::{Dict, Document, ObjId, Object, OpenOptions, SaveOptions};

/// The default appearance and the fonts of a form whose text is blue Times, 7 points high.
const SEVEN_POINTS: &str =
    "/DA (/TiRo 7 Tf 0 0 1 rg) /DR << /Font << /Helv 8 0 R /TiRo 9 0 R >> >>";

fn build(objects: &[(u32, String)]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = vec![0; objects.iter().map(|(n, _)| *n as usize).max().unwrap() + 1];
    for (number, body) in objects {
        offsets[*number as usize] = out.len();
        out.extend_from_slice(format!("{number} 0 obj\n{body}\nendobj\n").as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len()).as_bytes());
    for offset in &offsets[1..] {
        let kind = if *offset == 0 { 'f' } else { 'n' };
        out.extend_from_slice(format!("{offset:010} 00000 {kind} \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            offsets.len()
        )
        .as_bytes(),
    );
    out
}

/// One page of a form whose dictionary also holds `form`. Fields, in the order of their widgets:
/// - `own`, a text field in blue Times at 12 points, holding a value;
/// - `plain`, a text field without a default appearance;
/// - `twice`, a text field at 10 points with a value and two widgets, the first with a default
///   appearance of its own (14 points, red);
/// - `pick`, a combo box whose text a viewer fits, holding a value;
/// - `agree`, a check box; `sign`, a signature field;
/// - `group.child`, a text field under a parent whose default appearance says 8 points, gray;
/// - `tinted`, a text field whose default appearance sets a colour and no font.
fn form(form: &str) -> Document {
    let widget = "/Type /Annot /Subtype /Widget /P 3 0 R";
    let font = |name: &str| format!("<< /Type /Font /Subtype /Type1 /BaseFont /{name} >>");
    let objects = vec![
        (
            1,
            format!(
                "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [10 0 R 20 0 R 30 0 R \
                 40 0 R 50 0 R 60 0 R 70 0 R 80 0 R] {form} >> >>"
            ),
        ),
        (2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned()),
        (
            3,
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Annots [10 0 R 20 0 R \
             31 0 R 32 0 R 40 0 R 50 0 R 60 0 R 71 0 R 80 0 R] >>"
                .to_owned(),
        ),
        (8, font("Helvetica")),
        (9, font("Times-Roman")),
        (
            10,
            format!(
                "<< {widget} /FT /Tx /T (own) /Rect [100 700 300 720] \
                 /DA (0.2 0.4 0.6 rg /TiRo 12 Tf) /V (Hello) >>"
            ),
        ),
        (
            20,
            format!("<< {widget} /FT /Tx /T (plain) /Rect [100 660 300 680] >>"),
        ),
        (
            30,
            "<< /FT /Tx /T (twice) /DA (/Helv 10 Tf 0 g) /V (Both) /Kids [31 0 R 32 0 R] >>"
                .to_owned(),
        ),
        (
            31,
            format!(
                "<< {widget} /Parent 30 0 R /Rect [100 620 300 640] /DA (/Helv 14 Tf 1 0 0 rg) >>"
            ),
        ),
        (
            32,
            format!("<< {widget} /Parent 30 0 R /Rect [100 580 300 600] >>"),
        ),
        (
            40,
            format!(
                "<< {widget} /FT /Ch /Ff 131072 /T (pick) /Rect [100 540 300 560] \
                 /Opt [(One) (Two)] /DA (/Helv 0 Tf 0 g) /V (One) >>"
            ),
        ),
        (
            50,
            format!(
                "<< {widget} /FT /Btn /T (agree) /Rect [100 500 115 515] /DA (/ZaDb 0 Tf 0 g) >>"
            ),
        ),
        (
            60,
            format!("<< {widget} /FT /Sig /T (sign) /Rect [100 460 300 480] >>"),
        ),
        (
            70,
            "<< /T (group) /DA (/Helv 8 Tf 0.5 g) /Kids [71 0 R] >>".to_owned(),
        ),
        (
            71,
            format!("<< {widget} /FT /Tx /T (child) /Parent 70 0 R /Rect [100 420 300 440] >>"),
        ),
        (
            80,
            format!("<< {widget} /FT /Tx /T (tinted) /Rect [100 380 300 400] /DA (0 0 1 rg) >>"),
        ),
    ];
    Document::open(build(&objects), &OpenOptions::default()).unwrap()
}

/// The size each occurrence gives, with its field's name, in the order of the widgets.
fn sizes(doc: &Document) -> Vec<(String, f64)> {
    fields(doc, None)
        .unwrap()
        .into_iter()
        .map(|field| (field.name, field.font_size))
        .collect()
}

fn named(sizes: &[(&str, f64)]) -> Vec<(String, f64)> {
    sizes
        .iter()
        .map(|(name, size)| ((*name).to_owned(), *size))
        .collect()
}

#[test]
fn an_occurrence_gives_the_size_its_widget_its_field_or_the_form_sets() {
    assert_eq!(
        sizes(&form(SEVEN_POINTS)),
        named(&[
            ("own", 12.0),
            ("plain", 7.0),
            ("twice", 14.0),
            ("twice", 10.0),
            ("pick", 0.0),
            ("agree", 0.0),
            ("sign", 7.0),
            ("group.child", 8.0),
            ("tinted", 0.0),
        ])
    );
}

#[test]
fn a_field_no_default_appearance_reaches_gives_no_size() {
    let found = sizes(&form(""));
    assert_eq!(found[1], ("plain".to_owned(), 0.0));
    assert_eq!(found[6], ("sign".to_owned(), 0.0));
    assert_eq!(found[7], ("group.child".to_owned(), 8.0));
}

fn dict(doc: &Document, number: u32) -> Dict {
    match doc.object(ObjId::new(number)).unwrap() {
        Some(Object::Dict(dict)) => dict,
        other => panic!("object {number} is no dictionary: {other:?}"),
    }
}

/// The `/DA` object `number` carries itself.
fn da(doc: &Document, number: u32) -> Option<String> {
    match dict(doc, number).get(b"DA") {
        Some(Object::String(da)) => Some(String::from_utf8_lossy(da).into_owned()),
        _ => None,
    }
}

/// What the normal appearance of widget `number` draws, when it has one.
fn drawing(doc: &Document, number: u32) -> Option<String> {
    use std::io::Read as _;
    let normal = dict(doc, number)
        .get(b"AP")
        .and_then(Object::as_dict)
        .and_then(|appearances| appearances.get(b"N"))
        .and_then(Object::as_ref_id)?;
    let Some(Object::Stream(stream)) = doc.object(normal).unwrap() else {
        panic!("the appearance of {number} is no stream");
    };
    let mut drawn = String::new();
    flate2::read::ZlibDecoder::new(stream.data.as_slice())
        .read_to_string(&mut drawn)
        .unwrap();
    Some(drawn)
}

/// The form's dictionary and the names of its fonts (`/DR /Font`).
fn form_and_fonts(doc: &Document) -> (Dict, Vec<String>) {
    let Some(Object::Dict(catalog)) = doc.object(doc.catalog_id()).unwrap() else {
        panic!("no catalog");
    };
    let form = catalog.get(b"AcroForm").and_then(Object::as_dict).unwrap();
    let fonts = form
        .get(b"DR")
        .and_then(Object::as_dict)
        .and_then(|resources| resources.get(b"Font"))
        .and_then(Object::as_dict);
    let names = fonts.map_or_else(Vec::new, |fonts| {
        fonts
            .iter()
            .map(|(name, _)| String::from_utf8_lossy(name.as_bytes()).into_owned())
            .collect()
    });
    (form.clone(), names)
}

fn fill(doc: &mut Document, name: &str, text: &str) {
    let values = HashMap::from([(name.to_owned(), FillValue::Text(text.to_owned()))]);
    assert!(fill_fields(doc, &values).unwrap().refused.is_empty());
}

fn reopened(doc: &Document) -> Document {
    Document::open(
        doc.save(&SaveOptions::default()).unwrap(),
        &OpenOptions::default(),
    )
    .unwrap()
}

#[test]
fn a_size_set_keeps_the_font_and_the_colour_and_is_what_filling_draws() {
    let mut doc = form(SEVEN_POINTS);
    set_field_font_size(&mut doc, "own", 9.0).unwrap();
    assert_eq!(da(&doc, 10).as_deref(), Some("0.2 0.4 0.6 rg /TiRo 9 Tf"));
    // The field held a value: it is drawn again, at the new size.
    let drawn = drawing(&doc, 10).unwrap();
    assert!(
        drawn.contains("/Helv 9 Tf") && drawn.contains("(Hello)"),
        "{drawn}"
    );
    assert!(drawn.contains("0.2 0.4 0.6 rg"), "{drawn}");
    fill(&mut doc, "own", "Again");
    let drawn = drawing(&doc, 10).unwrap();
    assert!(
        drawn.contains("/Helv 9 Tf") && drawn.contains("(Again)"),
        "{drawn}"
    );
    // Read back from the file, the size is the field's, and the other fields kept theirs.
    let mut expected = sizes(&form(SEVEN_POINTS));
    expected[0].1 = 9.0;
    assert_eq!(sizes(&reopened(&doc)), expected);
}

#[test]
fn a_field_without_a_default_appearance_is_given_the_one_it_takes_with_the_size() {
    let mut doc = form(SEVEN_POINTS);
    set_field_font_size(&mut doc, "plain", 9.0).unwrap();
    // The form's: its font and its colour, not Helvetica.
    assert_eq!(da(&doc, 20).as_deref(), Some("/TiRo 9 Tf 0 0 1 rg"));
    assert_eq!(drawing(&doc, 20), None, "an empty field is not drawn");
    // Under a parent, the field is given its parent's and the parent keeps what it had.
    set_field_font_size(&mut doc, "group.child", 9.0).unwrap();
    assert_eq!(da(&doc, 71).as_deref(), Some("/Helv 9 Tf 0.5 g"));
    assert_eq!(da(&doc, 70).as_deref(), Some("/Helv 8 Tf 0.5 g"));
    // The form is left as it was: the signature field still reads its 7 points.
    let (form, fonts) = form_and_fonts(&doc);
    assert_eq!(
        form.get(b"DA"),
        Some(&Object::String(b"/TiRo 7 Tf 0 0 1 rg".to_vec()))
    );
    assert_eq!(fonts, ["Helv", "TiRo"]);
    assert_eq!(sizes(&doc)[6], ("sign".to_owned(), 7.0));
    fill(&mut doc, "plain", "Filled");
    let drawn = drawing(&doc, 20).unwrap();
    assert!(
        drawn.contains("/Helv 9 Tf") && drawn.contains("0 0 1 rg"),
        "{drawn}"
    );
}

#[test]
fn a_default_appearance_setting_no_font_is_given_helvetica_and_keeps_its_colour() {
    let mut doc = form(SEVEN_POINTS);
    set_field_font_size(&mut doc, "tinted", 9.0).unwrap();
    assert_eq!(da(&doc, 80).as_deref(), Some("/Helv 9 Tf 0 0 1 rg"));
    assert_eq!(sizes(&doc)[8], ("tinted".to_owned(), 9.0));
    // The form already names Helvetica: nothing of it changes.
    assert_eq!(form_and_fonts(&doc).1, ["Helv", "TiRo"]);
}

#[test]
fn a_field_no_default_appearance_reaches_becomes_helvetica_the_form_then_names() {
    let mut doc = form("");
    set_field_font_size(&mut doc, "plain", 9.0).unwrap();
    assert_eq!(da(&doc, 20).as_deref(), Some("/Helv 9 Tf 0 g"));
    let doc = reopened(&doc);
    // Helvetica alone is added: no default appearance for the form, no other font.
    let (form, fonts) = form_and_fonts(&doc);
    assert_eq!(fonts, ["Helv"]);
    assert_eq!(form.get(b"DA"), None);
    assert_eq!(sizes(&doc)[1], ("plain".to_owned(), 9.0));
    assert_eq!(sizes(&doc)[6], ("sign".to_owned(), 0.0));
}

#[test]
fn every_widget_follows_and_at_zero_a_viewer_fits_the_text() {
    let mut doc = form(SEVEN_POINTS);
    set_field_font_size(&mut doc, "twice", 9.0).unwrap();
    assert_eq!(da(&doc, 30).as_deref(), Some("/Helv 9 Tf 0 g"));
    assert_eq!(da(&doc, 31).as_deref(), Some("/Helv 9 Tf 1 0 0 rg"));
    assert_eq!(
        da(&doc, 32),
        None,
        "a widget without its own takes the field's"
    );
    for widget in [31, 32] {
        let drawn = drawing(&doc, widget).unwrap();
        assert!(
            drawn.contains("/Helv 9 Tf") && drawn.contains("(Both)"),
            "{drawn}"
        );
    }
    assert_eq!(sizes(&doc)[2..4], named(&[("twice", 9.0), ("twice", 9.0)]));
    set_field_font_size(&mut doc, "twice", 0.0).unwrap();
    assert_eq!(da(&doc, 30).as_deref(), Some("/Helv 0 Tf 0 g"));
    assert_eq!(da(&doc, 31).as_deref(), Some("/Helv 0 Tf 1 0 0 rg"));
    // Fitted to a widget 20 points high.
    assert!(drawing(&doc, 32).unwrap().contains("/Helv 17 Tf"));
    assert_eq!(sizes(&doc)[2..4], named(&[("twice", 0.0), ("twice", 0.0)]));
}

#[test]
fn a_choice_field_whose_text_was_fitted_takes_a_size() {
    let mut doc = form(SEVEN_POINTS);
    set_field_font_size(&mut doc, "pick", 11.5).unwrap();
    assert_eq!(da(&doc, 40).as_deref(), Some("/Helv 11.5 Tf 0 g"));
    let drawn = drawing(&doc, 40).unwrap();
    assert!(
        drawn.contains("/Helv 11.5 Tf") && drawn.contains("(One)"),
        "{drawn}"
    );
    assert_eq!(sizes(&doc)[4], ("pick".to_owned(), 11.5));
}

#[test]
fn what_takes_no_size_is_refused_and_the_document_left_as_it_was() {
    let mut doc = form(SEVEN_POINTS);
    let before = doc.save(&SaveOptions::default()).unwrap();
    let refusals = [
        ("agree", 9.0, "field kind"),
        ("sign", 9.0, "field kind"),
        ("nobody", 9.0, "field name"),
        ("own", 0.5, "font size"),
        ("own", 1000.5, "font size"),
        ("own", -9.0, "font size"),
        ("own", f64::NAN, "font size"),
        ("own", f64::INFINITY, "font size"),
    ];
    for (name, size, expected) in refusals {
        match set_field_font_size(&mut doc, name, size) {
            Err(Error::Pdf(sealwax_core::Error::InvalidArgument { what })) => {
                assert_eq!(what, expected, "{name} at {size}");
            }
            other => panic!("{name} at {size}: {other:?}"),
        }
    }
    assert_eq!(doc.save(&SaveOptions::default()).unwrap(), before);
}
