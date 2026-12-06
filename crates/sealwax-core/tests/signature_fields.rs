//! One rule says a signature field is signed: its value, or the one a parent hands down to it, is
//! a signature dictionary. The census, the metadata and `optimize` read it, on the document as it
//! stands.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::Duration;

use sealwax_core::{Document, Error, Kept, Limits, ObjId, Object, OpenOptions, optimize};

const SIGNATURE: &str = "<< /Type /Sig /Filter /Adobe.PPKLite /SubFilter /ETSI.CAdES.detached \
                         /ByteRange [0 10 20 30] /Contents <00> >>";

/// A one-page document whose form lists `fields`, the objects from 4 on being `objects`; the
/// signature dictionary is object 9.
fn form(fields: &str, objects: &[&str]) -> Vec<u8> {
    let catalog = format!("<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [{fields}] >> >>");
    let mut all: Vec<(u32, &str)> = vec![
        (1, &catalog),
        (2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        (3, "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>"),
        (9, SIGNATURE),
    ];
    all.extend((4..).zip(objects.iter().copied()));
    all.sort_by_key(|(number, _)| *number);
    common::pdf(&all, false)
}

fn open(data: Vec<u8>) -> Document {
    Document::open(data, &OpenOptions::default()).unwrap()
}

/// Each signature field: its name, and the object of the signature it holds (`None` for an
/// empty field or a signature written in place).
fn read(doc: &Document) -> Vec<(String, bool, Option<ObjId>)> {
    let mut fields: Vec<_> = doc
        .signature_fields()
        .unwrap()
        .into_iter()
        .map(|field| (field.name, field.signature.is_some(), field.signature_id))
        .collect();
    fields.sort();
    fields
}

#[test]
fn a_signature_a_parent_hands_down_is_held_by_its_named_kid() {
    // The parent 4 holds the type and the value; its kid 5 is the field, merged with its widget.
    let doc = open(form(
        "4 0 R",
        &[
            "<< /FT /Sig /T (Seal) /V 9 0 R /Kids [5 0 R] >>",
            "<< /Type /Annot /Subtype /Widget /T (1) /Parent 4 0 R /Rect [0 0 0 0] >>",
        ],
    ));
    assert_eq!(
        read(&doc),
        [("Seal.1".to_owned(), true, Some(ObjId::new(9)))]
    );
    assert_eq!(doc.metadata().signed_signature_fields, 1);
    assert_eq!(doc.census().form.signed_signature_fields, 1);
}

#[test]
fn a_type_a_parent_hands_down_makes_its_kid_a_signature_field() {
    let doc = open(form(
        "4 0 R",
        &[
            "<< /FT /Sig /T (Seal) /Kids [5 0 R] >>",
            "<< /Type /Annot /Subtype /Widget /T (1) /V 9 0 R /Parent 4 0 R /Rect [0 0 0 0] >>",
        ],
    ));
    assert_eq!(
        read(&doc),
        [("Seal.1".to_owned(), true, Some(ObjId::new(9)))]
    );
}

#[test]
fn a_value_that_is_no_dictionary_leaves_the_field_empty() {
    // The field 4 holds a string; the kid 6 of the signed parent 5 has a null value of its own.
    let doc = open(form(
        "4 0 R 5 0 R",
        &[
            "<< /FT /Sig /T (Text) /V (not a signature) >>",
            "<< /FT /Sig /T (Masked) /V 9 0 R /Kids [6 0 R] >>",
            "<< /T (1) /V null /Parent 5 0 R >>",
        ],
    ));
    assert_eq!(
        read(&doc),
        [
            ("Masked.1".to_owned(), false, None),
            ("Text".to_owned(), false, None)
        ]
    );
    let form = doc.census().form;
    assert_eq!(
        (form.signed_signature_fields, form.empty_signature_fields),
        (0, 2)
    );
}

#[test]
fn a_field_whose_kids_are_widgets_is_the_field() {
    // The kids 5 and 6 have neither a name nor a type: widgets of the field 4.
    let doc = open(form(
        "4 0 R 7 0 R",
        &[
            "<< /FT /Sig /T (Seal) /V 9 0 R /Kids [5 0 R 6 0 R] >>",
            "<< /Type /Annot /Subtype /Widget /Parent 4 0 R /Rect [0 0 0 0] >>",
            "<< /Type /Annot /Subtype /Widget /Parent 4 0 R /Rect [0 0 0 0] >>",
            "<< /FT /Tx /T (name) /V (a value) >>",
        ],
    ));
    assert_eq!(read(&doc), [("Seal".to_owned(), true, Some(ObjId::new(9)))]);
    assert_eq!(doc.census().form.fields, 2);
}

#[test]
fn the_metadata_count_the_document_as_it_stands() {
    let mut doc = open(form("4 0 R", &["<< /FT /Sig /T (Seal) /V 9 0 R >>"]));
    assert_eq!(doc.metadata().signed_signature_fields, 1);
    doc.set_object(
        ObjId::new(4),
        Object::Dict(match doc.object(ObjId::new(4)).unwrap() {
            Some(Object::Dict(mut field)) => {
                field.remove(b"V");
                field
            }
            other => panic!("not a field: {other:?}"),
        }),
    );
    assert_eq!(doc.metadata().signed_signature_fields, 0);
    assert!(
        doc.metadata().has_signatures,
        "the field is still there, empty"
    );
}

#[test]
fn optimize_keeps_a_document_signed_in_a_parent() {
    let data = form(
        "4 0 R",
        &[
            "<< /FT /Sig /T (Seal) /Kids [5 0 R] >>",
            "<< /T (1) /V 9 0 R /Parent 4 0 R >>",
        ],
    );
    let optimized = optimize(&data, &OpenOptions::default()).unwrap();
    assert_eq!(optimized.kept, Some(Kept::Signed));
    assert_eq!(optimized.data, data);
}

/// A one-page document whose form lists `fields`, with `objects` given by number.
fn numbered(fields: &str, objects: &[(u32, String)]) -> Vec<u8> {
    let catalog = format!("<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [{fields}] >> >>");
    let mut all: Vec<(u32, String)> = vec![
        (1, catalog),
        (2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned()),
        (
            3,
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>".to_owned(),
        ),
        (9, SIGNATURE.to_owned()),
    ];
    all.extend(objects.iter().cloned());
    all.sort_by_key(|(number, _)| *number);
    let borrowed: Vec<(u32, &str)> = all.iter().map(|(n, b)| (*n, b.as_str())).collect();
    common::pdf(&borrowed, false)
}

/// A chain of `levels` nodes from the field 10 down, the last a signature field holding the
/// signature 9.
fn chain(levels: u32) -> Vec<u8> {
    let mut objects: Vec<(u32, String)> = (0..levels)
        .map(|level| {
            let number = 10 + level;
            let parent = if level == 0 {
                String::new()
            } else {
                format!("/Parent {} 0 R", number - 1)
            };
            (
                number,
                format!("<< /T (n{level}) {parent} /Kids [{} 0 R] >>", number + 1),
            )
        })
        .collect();
    let last = 10 + levels;
    objects.push((
        last,
        format!("<< /FT /Sig /T (Seal) /V 9 0 R /Parent {} 0 R >>", last - 1),
    ));
    numbered("10 0 R", &objects)
}

#[test]
fn a_kid_listed_many_times_is_one_field_whatever_its_parent_holds() {
    // The parent 4 holds a large value, handed down, and lists its kid 5 two thousand times.
    let kids = vec!["5 0 R"; 2000].join(" ");
    let value = "A".repeat(200_000);
    let objects = vec![
        (
            4,
            format!("<< /FT /Tx /T (P) /V ({value}) /Kids [{kids}] >>"),
        ),
        (5, "<< /T (a) /Parent 4 0 R >>".to_owned()),
        (
            6,
            format!(
                "<< /FT /Sig /T (Seal) /Kids [{}] >>",
                vec!["7 0 R"; 2000].join(" ")
            ),
        ),
        (7, "<< /T (b) /V 9 0 R /Parent 6 0 R >>".to_owned()),
    ];
    let doc = open(numbered("4 0 R 6 0 R", &objects));
    assert_eq!(doc.census().form.fields, 2);
    assert_eq!(
        read(&doc),
        [("Seal.b".to_owned(), true, Some(ObjId::new(9)))]
    );
}

#[test]
fn named_kids_of_a_signed_parent_each_hold_its_signature() {
    let objects = vec![
        (
            4,
            "<< /FT /Sig /T (Seal) /V 9 0 R /Kids [5 0 R 6 0 R] >>".to_owned(),
        ),
        (5, "<< /T (a) /Parent 4 0 R >>".to_owned()),
        (6, "<< /T (b) /Parent 4 0 R >>".to_owned()),
    ];
    let doc = open(numbered("4 0 R", &objects));
    assert_eq!(
        read(&doc),
        [
            ("Seal.a".to_owned(), true, Some(ObjId::new(9))),
            ("Seal.b".to_owned(), true, Some(ObjId::new(9)))
        ]
    );
}

#[test]
fn a_field_whose_kid_is_itself_is_a_field() {
    let objects = vec![(
        4,
        "<< /FT /Sig /T (Seal) /V 9 0 R /Kids [4 0 R] >>".to_owned(),
    )];
    let doc = open(numbered("4 0 R", &objects));
    assert_eq!(read(&doc), [("Seal".to_owned(), true, Some(ObjId::new(9)))]);
    assert_eq!(doc.metadata().signed_signature_fields, 1);
}

#[test]
fn a_signature_field_deep_in_the_tree_is_read_and_past_32_levels_refused() {
    let doc = open(chain(20));
    let fields = doc.signature_fields().unwrap();
    assert_eq!(fields.len(), 1);
    assert!(fields[0].name.ends_with("n19.Seal"), "{}", fields[0].name);
    assert_eq!(doc.metadata().signed_signature_fields, 1);
    let deep = open(chain(40));
    assert!(matches!(
        deep.signature_fields(),
        Err(Error::LimitExceeded { .. })
    ));
}

#[test]
fn an_object_that_cannot_be_read_hides_no_signature_from_the_metadata() {
    // The field 6 is nested deeper than sealwax reads; the field 4 is signed.
    let nested = format!("{}1{}", "[".repeat(300), "]".repeat(300));
    let objects = vec![
        (4, "<< /FT /Sig /T (Seal) /V 9 0 R >>".to_owned()),
        (6, nested),
    ];
    let doc = open(numbered("4 0 R 6 0 R", &objects));
    assert!(matches!(
        doc.signature_fields(),
        Err(Error::LimitExceeded { .. })
    ));
    let metadata = doc.metadata();
    assert_eq!(metadata.signed_signature_fields, 1);
    assert!(metadata.has_forms && metadata.has_signatures);
}

#[test]
fn the_metadata_count_past_the_deadline() {
    let options =
        OpenOptions::default().limits(Limits::default().timeout(Duration::from_millis(50)));
    let doc = Document::open(
        form("4 0 R", &["<< /FT /Sig /T (Seal) /V 9 0 R >>"]),
        &options,
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert!(matches!(doc.signature_fields(), Err(Error::Timeout)));
    assert_eq!(doc.metadata().signed_signature_fields, 1);
}
