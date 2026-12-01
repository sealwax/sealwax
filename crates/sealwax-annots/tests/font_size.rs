//! The size of a field's text: read from its default appearance (`/DA`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use sealwax_annots::fields;
use sealwax_core::{Document, OpenOptions};

/// The default appearance and the fonts of a form whose text is 7 points high.
const SEVEN_POINTS: &str = "/DA (/Helv 7 Tf 0 g) /DR << /Font << /Helv 8 0 R /TiRo 9 0 R >> >>";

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
/// - `group.child`, a text field under a parent whose default appearance says 8 points.
fn form(form: &str) -> Document {
    let widget = "/Type /Annot /Subtype /Widget /P 3 0 R";
    let font = |name: &str| format!("<< /Type /Font /Subtype /Type1 /BaseFont /{name} >>");
    let objects = vec![
        (
            1,
            format!(
                "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [10 0 R 20 0 R 30 0 R \
                 40 0 R 50 0 R 60 0 R 70 0 R] {form} >> >>"
            ),
        ),
        (2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned()),
        (
            3,
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Annots [10 0 R 20 0 R \
             31 0 R 32 0 R 40 0 R 50 0 R 60 0 R 71 0 R] >>"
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
            "<< /T (group) /DA (/Helv 8 Tf 0 g) /Kids [71 0 R] >>".to_owned(),
        ),
        (
            71,
            format!("<< {widget} /FT /Tx /T (child) /Parent 70 0 R /Rect [100 420 300 440] >>"),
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
