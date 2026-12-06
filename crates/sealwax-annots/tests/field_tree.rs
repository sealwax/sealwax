//! A form's field tree past what sealwax reads is refused before anything changes, by every
//! operation that walks it, as the census and signing refuse it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use sealwax_annots::{Error, NewField, NewFieldKind, TemplateOptions, add_field, clear_template};
use sealwax_core::{Document, OpenOptions};

/// A one-page document whose form is a chain of `levels` fields, each the parent of the next, the
/// last one a text field with a value.
fn chain(levels: u32) -> Document {
    let last = 3 + levels;
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] >> >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>".to_owned(),
    ];
    for number in 4..last {
        objects.push(format!("<< /T (l{number}) /Kids [{} 0 R] >>", number + 1));
    }
    objects.push(format!(
        "<< /FT /Tx /T (leaf) /V (Kept) /Parent {} 0 R >>",
        last - 1
    ));
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (index, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", index + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    Document::open(out, &OpenOptions::default()).unwrap()
}

fn refused<T: std::fmt::Debug>(result: Result<T, Error>) -> bool {
    matches!(
        result,
        Err(Error::Pdf(sealwax_core::Error::LimitExceeded {
            what: "field_tree"
        }))
    )
}

#[test]
fn a_template_is_not_made_of_a_form_deeper_than_sealwax_reads() {
    // 34 levels: the value of the last field would be left in the template.
    let mut doc = chain(34);
    assert!(refused(clear_template(
        &mut doc,
        &TemplateOptions::new("x")
    )));
    assert!(!doc.is_modified());
    // 32 levels are read, and the value goes.
    let mut doc = chain(32);
    assert_eq!(
        clear_template(&mut doc, &TemplateOptions::new("x"))
            .unwrap()
            .fields,
        1
    );
}

#[test]
fn a_field_is_not_added_to_a_form_deeper_than_sealwax_reads() {
    let field = NewField::new("added", NewFieldKind::Text, 0, [10.0, 10.0, 100.0, 30.0]);
    let mut doc = chain(34);
    assert!(refused(add_field(&mut doc, &field)));
    assert!(!doc.is_modified());
    assert!(add_field(&mut chain(32), &field).is_ok());
}
