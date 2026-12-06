//! The form's field tree as the operations of annots read it: past what sealwax reads it is
//! refused before anything changes, as the census and signing refuse it; its terminal fields are
//! the census's; a widget on a page is read up its `/Parent` chain.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use sealwax_annots::{
    Error, FieldKind, NewField, NewFieldKind, TemplateOptions, add_field, clear_template, fields,
};
use sealwax_core::{Document, OpenOptions};

/// A one-page document whose form lists the field 4, the objects from 4 on being `objects`, the
/// page showing the annotations `annots`.
fn document(annots: &str, objects: &[String]) -> Document {
    let mut all = vec![
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] >> >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Annots [{annots}] >>"),
    ];
    all.extend_from_slice(objects);
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (index, body) in all.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", index + 1).as_bytes());
    }
    let xref = out.len();
    let size = all.len() + 1;
    out.extend_from_slice(format!("xref\n0 {size}\n0000000000 65535 f \n").as_bytes());
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
    );
    Document::open(out, &OpenOptions::default()).unwrap()
}

/// A form that is a chain of `levels` fields, each the parent of the next, the last one a text
/// field with a value.
fn chain(levels: u32) -> Document {
    let last = 3 + levels;
    let mut objects: Vec<String> = (4..last)
        .map(|number| format!("<< /T (l{number}) /Kids [{} 0 R] >>", number + 1))
        .collect();
    objects.push(format!(
        "<< /FT /Tx /T (leaf) /V (Kept) /Parent {} 0 R >>",
        last - 1
    ));
    document("", &objects)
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

#[test]
fn a_field_without_a_name_is_counted_among_the_fields_a_template_clears() {
    let mut doc = document("", &["<< /FT /Tx /V (Kept) >>".to_owned()]);
    let cleared = clear_template(&mut doc, &TemplateOptions::new("x")).unwrap();
    assert_eq!(cleared.fields, 1);
}

#[test]
fn a_widget_without_its_parent_is_read_on_its_own_from_the_page() {
    // The signed field 4 lists its widget 5, shown on the page, but 5 names no parent.
    let doc = document(
        "5 0 R",
        &[
            "<< /FT /Sig /T (Seal) /V 6 0 R /Kids [5 0 R] >>".to_owned(),
            "<< /Type /Annot /Subtype /Widget /Rect [10 10 50 30] >>".to_owned(),
            "<< /Type /Sig /Filter /Adobe.PPKLite /ByteRange [0 0 0 0] /Contents <00> >>"
                .to_owned(),
        ],
    );
    // The form's field tree: one signed field, Seal.
    assert_eq!(doc.metadata().signed_signature_fields, 1);
    // The page: a widget of no named field and no type.
    let shown = fields(&doc, None).unwrap();
    assert_eq!(shown.len(), 1);
    assert_eq!(
        (shown[0].name.as_str(), shown[0].kind),
        ("", FieldKind::Other)
    );
}

/// A form whose field `f` sits under 5, a node with neither a name nor a type, under the top
/// node 4 named `top` (or unnamed when `top` is empty).
fn under_an_untyped_node(top: &str) -> Document {
    let name = if top.is_empty() {
        String::new()
    } else {
        format!("/T ({top})")
    };
    document(
        "",
        &[
            format!("<< {name} /Kids [5 0 R] >>"),
            "<< /Parent 4 0 R /Kids [6 0 R] >>".to_owned(),
            "<< /FT /Tx /T (f) /V (Kept) /Parent 5 0 R >>".to_owned(),
        ],
    )
}

#[test]
fn a_template_clears_a_field_under_a_node_with_neither_name_nor_type() {
    let mut doc = under_an_untyped_node("p");
    let cleared = clear_template(&mut doc, &TemplateOptions::new("x")).unwrap();
    assert_eq!(cleared.fields, 1);
    let Some(sealwax_core::Object::Dict(field)) = doc.object(sealwax_core::ObjId::new(6)).unwrap()
    else {
        panic!("the field");
    };
    assert!(!field.contains_key(b"V"));
}

#[test]
fn a_name_taken_under_a_node_with_neither_name_nor_type_is_refused() {
    let field = NewField::new("f", NewFieldKind::Text, 0, [10.0, 10.0, 100.0, 30.0]);
    assert!(matches!(
        add_field(&mut under_an_untyped_node(""), &field),
        Err(Error::Pdf(sealwax_core::Error::FieldNameTaken))
    ));
}
