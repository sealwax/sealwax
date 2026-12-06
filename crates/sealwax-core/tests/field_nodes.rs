//! The field tree read two ways: from the form's `/Fields` down (`field_nodes`, the walk the
//! census and `signature_fields` read), and from a field or widget up its `/Parent` chain
//! (`inherited_entry`, `field_full_name`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use sealwax_core::{Dict, Document, Error, ObjId, Object, OpenOptions};

/// A one-page document whose form lists `fields`, the objects from 4 on being `objects`.
fn form(fields: &str, objects: &[String]) -> Document {
    let catalog = format!("<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [{fields}] >> >>");
    let mut all: Vec<(u32, &str)> = vec![
        (1, &catalog),
        (2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        (3, "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>"),
    ];
    all.extend((4..).zip(objects.iter().map(String::as_str)));
    Document::open(common::pdf(&all, false), &OpenOptions::default()).unwrap()
}

fn strings(objects: &[&str]) -> Vec<String> {
    objects.iter().map(|o| (*o).to_owned()).collect()
}

/// Each node: its full name, its object number, whether it is terminal, its widgets' numbers.
fn nodes(doc: &Document) -> Vec<(String, u32, bool, Vec<u32>)> {
    let mut found: Vec<_> = doc
        .field_nodes()
        .unwrap()
        .into_iter()
        .map(|node| {
            (
                node.name,
                node.id.unwrap().number,
                node.terminal,
                node.widgets.iter().map(|id| id.number).collect(),
            )
        })
        .collect();
    found.sort();
    found
}

fn dict(doc: &Document, number: u32) -> Dict {
    match doc.object(ObjId::new(number)).unwrap() {
        Some(Object::Dict(dict)) => dict,
        other => panic!("object {number}: {other:?}"),
    }
}

#[test]
fn a_field_lists_its_widgets_and_a_kid_with_a_type_of_its_own_is_a_field() {
    // 4 has a name and one kid, 5, with a type but no name of its own: 5 is the field, and 4
    // is not terminal. 5's widgets are 6 and 7.
    let doc = form(
        "4 0 R",
        &strings(&[
            "<< /T (person) /Kids [5 0 R] >>",
            "<< /FT /Tx /Parent 4 0 R /Kids [6 0 R 7 0 R] >>",
            "<< /Type /Annot /Subtype /Widget /Parent 5 0 R /Rect [0 0 10 10] >>",
            "<< /Type /Annot /Subtype /Widget /Parent 5 0 R /Rect [0 20 10 30] >>",
        ]),
    );
    assert_eq!(
        nodes(&doc),
        [
            ("person".to_owned(), 4, false, vec![]),
            ("person".to_owned(), 5, true, vec![6, 7]),
        ]
    );
}

#[test]
fn a_kid_listed_twice_is_one_field() {
    let doc = form(
        "4 0 R",
        &strings(&[
            "<< /T (group) /Kids [5 0 R 5 0 R] >>",
            "<< /FT /Tx /T (name) /Parent 4 0 R /Subtype /Widget >>",
        ]),
    );
    assert_eq!(
        nodes(&doc),
        [
            ("group".to_owned(), 4, false, vec![]),
            ("group.name".to_owned(), 5, true, vec![]),
        ]
    );
}

#[test]
fn a_field_tree_deeper_than_32_levels_is_refused() {
    // Each object from 4 on is the parent of the next: 34 levels.
    let mut objects: Vec<String> = (4..37)
        .map(|n| format!("<< /T (l{n}) /Kids [{} 0 R] >>", n + 1))
        .collect();
    objects.push("<< /FT /Tx /T (leaf) >>".to_owned());
    let doc = form("4 0 R", &objects);
    assert!(matches!(
        doc.field_nodes(),
        Err(Error::LimitExceeded { what: "field_tree" })
    ));
    // 32 levels are read.
    let mut objects: Vec<String> = (4..35)
        .map(|n| format!("<< /T (l{n}) /Kids [{} 0 R] >>", n + 1))
        .collect();
    objects.push("<< /FT /Tx /T (leaf) >>".to_owned());
    assert_eq!(form("4 0 R", &objects).field_nodes().unwrap().len(), 32);
}

#[test]
fn full_names_past_16_mib_are_refused() {
    // A name of one MiB over twenty kids: each kid's full name carries it.
    let long = "n".repeat(1 << 20);
    let kids: Vec<String> = (5..25).map(|n| format!("{n} 0 R")).collect();
    let mut objects = vec![format!("<< /T ({long}) /Kids [{}] >>", kids.join(" "))];
    objects.extend((5..25).map(|n| format!("<< /FT /Tx /T (k{n}) /Parent 4 0 R >>")));
    let doc = form("4 0 R", &objects);
    assert!(matches!(
        doc.field_nodes(),
        Err(Error::LimitExceeded {
            what: "field_names"
        })
    ));
}

#[test]
fn an_entry_is_inherited_up_the_parent_chain_and_the_name_read_from_the_top() {
    let doc = form(
        "4 0 R",
        &strings(&[
            "<< /FT /Btn /Ff 32768 /T (choice) /Kids [5 0 R] >>",
            "<< /T (yes) /Parent 4 0 R /Kids [6 0 R] >>",
            "<< /Type /Annot /Subtype /Widget /Parent 5 0 R /Ff 0 /Rect [0 0 10 10] >>",
        ]),
    );
    let widget = dict(&doc, 6);
    assert_eq!(
        doc.inherited_entry(&widget, b"FT").unwrap(),
        Some(Object::Name("Btn".into()))
    );
    // Its own entry first.
    assert_eq!(
        doc.inherited_entry(&widget, b"Ff").unwrap(),
        Some(Object::Integer(0))
    );
    assert_eq!(doc.inherited_entry(&widget, b"V").unwrap(), None);
    assert_eq!(doc.field_full_name(&widget).unwrap(), "choice.yes");
}

#[test]
fn a_parent_chain_is_followed_33_parents_up_and_a_loop_ends() {
    // 4 holds the type; each object from 5 on is the kid of the one before: object 37 is 33
    // parents below 4, the widget of a field 32 levels down; object 38 is 34.
    let mut objects = vec!["<< /FT /Tx /T (top) >>".to_owned()];
    objects.extend((5..39).map(|n| format!("<< /T (l{n}) /Parent {} 0 R >>", n - 1)));
    let doc = form("4 0 R", &objects);
    let tx = Some(Object::Name("Tx".into()));
    assert_eq!(doc.inherited_entry(&dict(&doc, 37), b"FT").unwrap(), tx);
    assert!(
        doc.field_full_name(&dict(&doc, 37))
            .unwrap()
            .starts_with("top.l5.")
    );
    assert_eq!(doc.inherited_entry(&dict(&doc, 38), b"FT").unwrap(), None);
    // 4 and 5 are each other's parent.
    let looped = form(
        "4 0 R",
        &strings(&["<< /T (a) /Parent 5 0 R >>", "<< /T (b) /Parent 4 0 R >>"]),
    );
    assert_eq!(
        looped.inherited_entry(&dict(&looped, 4), b"FT").unwrap(),
        None
    );
    assert!(
        !looped
            .field_full_name(&dict(&looped, 4))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_widget_without_its_parent_belongs_to_its_field_read_down_but_not_read_up() {
    // The signed field 4 holds its widget 5 in its /Kids, but 5 does not name 4 as its parent.
    let doc = form(
        "4 0 R",
        &strings(&[
            "<< /FT /Sig /T (Seal) /V 6 0 R /Kids [5 0 R] >>",
            "<< /Type /Annot /Subtype /Widget /Rect [0 0 10 10] >>",
            "<< /Type /Sig /Filter /Adobe.PPKLite /ByteRange [0 0 0 0] /Contents <00> >>",
        ]),
    );
    // Read down from /Fields, as the census and signing read it: 5 is the widget of Seal.
    assert_eq!(nodes(&doc), [("Seal".to_owned(), 4, true, vec![5])]);
    assert_eq!(doc.signature_fields().unwrap().len(), 1);
    // Read up from the widget, as a reader starting from the page does: no field.
    let widget = dict(&doc, 5);
    assert_eq!(doc.inherited_entry(&widget, b"FT").unwrap(), None);
    assert_eq!(doc.field_full_name(&widget).unwrap(), "");
}

#[test]
fn a_kid_with_kids_of_its_own_is_a_field_even_without_a_name_or_a_type() {
    // 5 has neither a name nor a type, but holds the field 6, signed, and its widget 7.
    let doc = form(
        "4 0 R",
        &strings(&[
            "<< /T (p) /Kids [5 0 R] >>",
            "<< /Parent 4 0 R /Kids [6 0 R] >>",
            "<< /FT /Sig /T (f) /V 8 0 R /Parent 5 0 R /Kids [7 0 R] >>",
            "<< /Type /Annot /Subtype /Widget /Parent 6 0 R /Rect [0 0 10 10] >>",
            "<< /Type /Sig /Filter /Adobe.PPKLite /ByteRange [0 0 0 0] /Contents <00> >>",
        ]),
    );
    assert_eq!(
        nodes(&doc),
        [
            ("p".to_owned(), 4, false, vec![]),
            ("p".to_owned(), 5, false, vec![]),
            ("p.f".to_owned(), 6, true, vec![7]),
        ]
    );
    let signed = doc.signature_fields().unwrap();
    assert_eq!(signed.len(), 1);
    assert_eq!(signed[0].name, "p.f");
    assert_eq!(doc.metadata().signed_signature_fields, 1);
}

#[test]
fn a_field_s_widgets_are_its_kids_that_are_widgets() {
    // The signature field 4 lists its widget 5 and 6, an annotation that is no widget.
    let doc = form(
        "4 0 R",
        &strings(&[
            "<< /FT /Sig /T (Seal) /Kids [5 0 R 6 0 R] >>",
            "<< /Type /Annot /Subtype /Widget /Parent 4 0 R /Rect [0 0 10 10] >>",
            "<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] >>",
        ]),
    );
    assert_eq!(nodes(&doc), [("Seal".to_owned(), 4, true, vec![5])]);
    let fields = doc.signature_fields().unwrap();
    assert_eq!(fields[0].widgets, [ObjId::new(5)]);
}
