//! Signature fields taken out of a form by name: the fields, their widgets, the certification's
//! lock they set and the validation data, and nothing of what another signature holds.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use sealwax_annots::{FieldKind, fields, remove_signatures};
use sealwax_core::{
    Cipher, Dict, Document, Encrypt, ObjId, Object, OpenOptions, SaveOptions, XrefFormat,
};

/// The value of the signatures of these documents: written in hexadecimal, `OLD-SIGNATURE`.
const VALUE: &str = "<4F4C442D5349474E4154555245>";

fn build(objects: &[String]) -> Vec<u8> {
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
    out
}

/// A document of one page: object 1 its catalog, holding `catalog`, 2 its pages, 3 its page,
/// holding `page`, then `extra` from object 4.
fn document(catalog: &str, page: &str, extra: &[&str]) -> Vec<u8> {
    let mut objects = vec![
        format!("<< /Type /Catalog /Pages 2 0 R {catalog} >>"),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] {page} >>"),
    ];
    objects.extend(extra.iter().map(|body| (*body).to_owned()));
    build(&objects)
}

/// A signature dictionary holding `VALUE`.
fn signature() -> String {
    format!(
        "<< /Type /Sig /Filter /Adobe.PPKLite /SubFilter /ETSI.CAdES.detached \
         /ByteRange [0 10 20 30] /Contents {VALUE} >>"
    )
}

/// A signature field merged with its invisible widget on the page, named `name`, its value
/// `value` (none for an empty field).
fn merged(name: &str, value: Option<u32>) -> String {
    let value = value.map(|v| format!("/V {v} 0 R")).unwrap_or_default();
    format!(
        "<< /Type /Annot /Subtype /Widget /FT /Sig /T ({name}) {value} \
         /Rect [0 0 0 0] /F 132 /P 3 0 R >>"
    )
}

fn open(data: Vec<u8>) -> Document {
    Document::open(data, &OpenOptions::default()).unwrap()
}

/// `doc` saved in full with a cross-reference table, no object stream hiding a value.
fn saved(doc: &Document) -> Vec<u8> {
    doc.save(&SaveOptions::default().xref(XrefFormat::Table))
        .unwrap()
}

fn resolved(doc: &Document, value: Option<&Object>) -> Option<Object> {
    match value? {
        Object::Ref(id) => doc.object(*id).unwrap(),
        other => Some(other.clone()),
    }
}

fn catalog(doc: &Document) -> Dict {
    doc.object(doc.catalog_id())
        .unwrap()
        .unwrap()
        .as_dict()
        .unwrap()
        .clone()
}

fn form(doc: &Document) -> Dict {
    resolved(doc, catalog(doc).get(b"AcroForm"))
        .unwrap()
        .as_dict()
        .unwrap()
        .clone()
}

/// The number of entries of the array `dict` holds, or refers to, under `key`.
fn count(doc: &Document, dict: &Dict, key: &[u8]) -> usize {
    match resolved(doc, dict.get(key)) {
        Some(Object::Array(items)) => items.len(),
        _ => 0,
    }
}

fn page(doc: &Document) -> Dict {
    doc.object(doc.page_ids()[0].unwrap())
        .unwrap()
        .unwrap()
        .as_dict()
        .unwrap()
        .clone()
}

fn holds(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// Whether `pdf` holds the signatures' value, in hexadecimal or as text.
fn holds_value(pdf: &[u8]) -> bool {
    holds(pdf, &VALUE.as_bytes()[1..VALUE.len() - 1]) || holds(pdf, b"OLD-SIGNATURE")
}

#[test]
fn a_certification_goes_with_its_widget_its_lock_and_the_validation_data() {
    let sig = signature();
    let field = merged("Seal_1", Some(6));
    let data = document(
        "/AcroForm 4 0 R /Perms << /DocMDP 6 0 R >> /DSS 7 0 R",
        "/Annots [5 0 R 8 0 R]",
        &[
            "<< /Fields [5 0 R] /SigFlags 3 >>",
            &field,
            &sig,
            "<< /Type /DSS /Certs [] >>",
            "<< /Type /Annot /Subtype /Link /Rect [10 10 50 50] >>",
        ],
    );
    assert!(holds_value(&data));
    let mut doc = open(data);
    assert_eq!(remove_signatures(&mut doc, "Seal_").unwrap(), 1);
    // The bytes it was opened from still hold the signature: an incremental save is refused.
    assert!(doc.save_incremental().is_err());
    let pdf = saved(&doc);
    assert!(
        !holds_value(&pdf),
        "the signature's value is still in the file"
    );
    let doc = open(pdf);
    let catalog = catalog(&doc);
    assert!(!catalog.contains_key(b"Perms"));
    assert!(!catalog.contains_key(b"DSS"));
    let form = form(&doc);
    assert_eq!(count(&doc, &form, b"Fields"), 0);
    assert!(!form.contains_key(b"SigFlags"));
    // The link stays, alone.
    assert_eq!(count(&doc, &page(&doc), b"Annots"), 1);
    assert!(fields(&doc, None).unwrap().is_empty());
}

#[test]
fn a_field_under_a_parent_with_two_widgets_and_one_without_any_go_and_the_parent_with_them() {
    let sig = signature();
    // Object 5, the parent `Group`; 6, its signature field with the widgets 7 and 8; 9, a
    // signature field no page shows; 10, the page's annotations, an array of its own.
    let data = document(
        "/AcroForm 4 0 R",
        "/Annots 10 0 R",
        &[
            "<< /Fields [5 0 R 9 0 R] /SigFlags 3 >>",
            "<< /T (Group) /Kids [6 0 R] >>",
            "<< /T (Seal_2) /FT /Sig /Parent 5 0 R /Kids [7 0 R 8 0 R] /V 11 0 R >>",
            "<< /Type /Annot /Subtype /Widget /Parent 6 0 R /Rect [10 10 90 40] /P 3 0 R >>",
            "<< /Type /Annot /Subtype /Widget /Parent 6 0 R /Rect [10 50 90 80] /P 3 0 R >>",
            "<< /T (Seal_3) /FT /Sig >>",
            "[7 0 R 8 0 R]",
            &sig,
        ],
    );
    let mut doc = open(data);
    assert_eq!(remove_signatures(&mut doc, "Group.Seal_").unwrap(), 1);
    assert_eq!(remove_signatures(&mut doc, "Seal_").unwrap(), 1);
    let pdf = saved(&doc);
    assert!(!holds_value(&pdf));
    let doc = open(pdf);
    let form = form(&doc);
    // The parent, left without kids, goes with its field.
    assert_eq!(count(&doc, &form, b"Fields"), 0);
    assert_eq!(count(&doc, &page(&doc), b"Annots"), 0);
    assert!(!form.contains_key(b"SigFlags"));
}

#[test]
fn a_signature_of_another_name_keeps_its_field_its_lock_and_the_validation_data() {
    let sig = signature();
    let ours = merged("Seal_1", Some(7));
    let theirs = merged("Visa", Some(8));
    // The certification is `Visa`'s, and `/Perms` an object of its own.
    let data = document(
        "/AcroForm 4 0 R /Perms 9 0 R /DSS 10 0 R",
        "/Annots [5 0 R 6 0 R]",
        &[
            "<< /Fields [5 0 R 6 0 R] /SigFlags 3 >>",
            &ours,
            &theirs,
            &sig,
            &sig,
            "<< /DocMDP 8 0 R >>",
            "<< /Type /DSS /Certs [] >>",
        ],
    );
    let mut doc = open(data);
    assert_eq!(remove_signatures(&mut doc, "Seal_").unwrap(), 1);
    let doc = open(saved(&doc));
    let catalog = catalog(&doc);
    let perms = resolved(&doc, catalog.get(b"Perms")).unwrap();
    assert!(perms.as_dict().unwrap().contains_key(b"DocMDP"));
    assert!(catalog.contains_key(b"DSS"));
    let form = form(&doc);
    assert_eq!(form.get(b"SigFlags").and_then(Object::as_i64), Some(3));
    let left = fields(&doc, None).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].name, "Visa");
    assert_eq!(left[0].kind, FieldKind::Signature);
}

#[test]
fn an_empty_signature_field_left_keeps_the_flag_that_says_so() {
    let sig = signature();
    let ours = merged("Seal_1", Some(7));
    let empty = merged("Witness", None);
    // `/Fields` is an array of its own.
    let data = document(
        "/AcroForm 4 0 R /DSS 9 0 R",
        "/Annots [5 0 R 6 0 R]",
        &[
            "<< /Fields 8 0 R /SigFlags 3 >>",
            &ours,
            &empty,
            &sig,
            "[5 0 R 6 0 R]",
            "<< /Type /DSS /Certs [] >>",
        ],
    );
    let mut doc = open(data);
    assert_eq!(remove_signatures(&mut doc, "Seal_").unwrap(), 1);
    let doc = open(saved(&doc));
    assert!(!catalog(&doc).contains_key(b"DSS"));
    let form = form(&doc);
    assert_eq!(count(&doc, &form, b"Fields"), 1);
    assert_eq!(form.get(b"SigFlags").and_then(Object::as_i64), Some(1));
}

#[test]
fn no_signature_field_of_that_name_leaves_the_document_as_it_was() {
    let sig = signature();
    let theirs = merged("Visa", Some(7));
    // A text field whose name starts the same way is no signature field.
    let data = document(
        "/AcroForm 4 0 R",
        "/Annots [5 0 R 6 0 R]",
        &[
            "<< /Fields [5 0 R 6 0 R] /SigFlags 3 >>",
            &theirs,
            "<< /Type /Annot /Subtype /Widget /FT /Tx /T (Seal_note) \
             /Rect [10 10 90 40] /P 3 0 R >>",
            &sig,
        ],
    );
    let mut doc = open(data.clone());
    assert_eq!(remove_signatures(&mut doc, "Seal_").unwrap(), 0);
    assert_eq!(doc.save_incremental().unwrap(), data);
    let mut plain = open(document("", "", &[]));
    assert_eq!(remove_signatures(&mut plain, "").unwrap(), 0);
}

#[test]
fn an_encrypted_document_loses_them_and_saves_decrypted() {
    let sig = signature();
    let field = merged("Seal_1", Some(6));
    let data = document(
        "/AcroForm 4 0 R /Perms << /DocMDP 6 0 R >>",
        "/Annots [5 0 R]",
        &["<< /Fields [5 0 R] /SigFlags 3 >>", &field, &sig],
    );
    let encrypt = Encrypt {
        cipher: Cipher::Aes256,
        owner_password: "owner".to_owned(),
        user_password: String::new(),
        permissions: 4 | 256,
        seed: [7; 32],
    };
    let encrypted = open(data)
        .save(&SaveOptions::default().encrypt(encrypt))
        .unwrap();
    let mut doc = open(encrypted);
    assert!(doc.is_encrypted());
    assert_eq!(remove_signatures(&mut doc, "Seal_").unwrap(), 1);
    let pdf = saved(&doc);
    assert!(!holds_value(&pdf));
    let doc = open(pdf);
    assert!(!doc.is_encrypted());
    assert!(!catalog(&doc).contains_key(b"Perms"));
    assert!(fields(&doc, None).unwrap().is_empty());
}

#[test]
fn a_signature_of_another_name_keeps_its_place_in_the_structure_tree() {
    let sig = signature();
    // The widgets 5 and 6 sign with the values 7 and 8; the structure tree (9) ties them through
    // the elements 10 and 11, which the parent tree gives for their keys 0 and 1.
    let data = document(
        "/AcroForm 4 0 R /StructTreeRoot 9 0 R /MarkInfo << /Marked true >>",
        "/Annots [5 0 R 6 0 R]",
        &[
            "<< /Fields [5 0 R 6 0 R] /SigFlags 3 >>",
            "<< /Type /Annot /Subtype /Widget /FT /Sig /T (Seal_1) /V 7 0 R \
             /Rect [10 10 110 30] /P 3 0 R /StructParent 0 >>",
            "<< /Type /Annot /Subtype /Widget /FT /Sig /T (Other_1) /V 8 0 R \
             /Rect [10 40 110 60] /P 3 0 R /StructParent 1 >>",
            &sig,
            &sig,
            "<< /Type /StructTreeRoot /K [10 0 R 11 0 R] /ParentTree << /Nums [0 10 0 R 1 11 0 R] >> >>",
            "<< /Type /StructElem /S /Form /P 9 0 R /K << /Type /OBJR /Obj 5 0 R >> >>",
            "<< /Type /StructElem /S /Form /P 9 0 R /K << /Type /OBJR /Obj 6 0 R >> >>",
        ],
    );
    let mut doc = open(data);
    assert_eq!(remove_signatures(&mut doc, "Seal_").unwrap(), 1);
    let doc = open(saved(&doc));
    let root = resolved(&doc, catalog(&doc).get(b"StructTreeRoot")).unwrap();
    let root = root.as_dict().unwrap();
    let Some(Object::Array(kids)) = resolved(&doc, root.get(b"K")) else {
        panic!("the root lost its kids");
    };
    assert_eq!(kids.len(), 1);
    let element = resolved(&doc, kids.first()).unwrap();
    let reference = element.as_dict().unwrap().get(b"K").unwrap().clone();
    let widget = resolved(&doc, reference.as_dict().unwrap().get(b"Obj")).unwrap();
    let widget = widget.as_dict().unwrap();
    assert_eq!(
        widget.get(b"T").and_then(Object::as_string),
        Some(&b"Other_1"[..])
    );
    assert!(
        widget.contains_key(b"V"),
        "the other signature lost its value"
    );
    let tree = resolved(&doc, root.get(b"ParentTree")).unwrap();
    let Some(Object::Array(nums)) = resolved(&doc, tree.as_dict().unwrap().get(b"Nums")) else {
        panic!("the parent tree lost its entries");
    };
    assert_eq!(nums.first().and_then(Object::as_i64), Some(1));
    assert_eq!(nums.len(), 2);
    assert_eq!(count(&doc, &page(&doc), b"Annots"), 1);
}

#[test]
fn a_tagged_document_keeps_nothing_of_the_widget_its_structure_reached() {
    let sig = signature();
    let look = "BT (Signed by the signer) Tj ET";
    let appearance = format!(
        "<< /Type /XObject /Subtype /Form /BBox [0 0 100 20] /Length {} >>\nstream\n{look}\nendstream",
        look.len()
    );
    // The widget, object 5, is reached from the structure tree (8) through the `/OBJR` of the
    // element 9, which the parent tree gives for its key 0; the element 10 holds the page's
    // text, which the parent tree gives for the page's key 1.
    let data = document(
        "/AcroForm 4 0 R /StructTreeRoot 8 0 R /MarkInfo << /Marked true >>",
        "/Annots [5 0 R] /StructParents 1",
        &[
            "<< /Fields [5 0 R] /SigFlags 3 >>",
            "<< /Type /Annot /Subtype /Widget /FT /Sig /T (Seal_1) /V 6 0 R /AP << /N 7 0 R >> \
             /Rect [10 10 110 30] /P 3 0 R /StructParent 0 >>",
            &sig,
            &appearance,
            "<< /Type /StructTreeRoot /K [9 0 R 10 0 R] /ParentTree << /Nums [0 9 0 R 1 [10 0 R]] >> >>",
            "<< /Type /StructElem /S /Form /P 8 0 R /Alt (Signature box) \
             /K << /Type /OBJR /Obj 5 0 R /Pg 3 0 R >> >>",
            "<< /Type /StructElem /S /P /P 8 0 R /Pg 3 0 R /K 0 >>",
        ],
    );
    let mut doc = open(data);
    assert_eq!(remove_signatures(&mut doc, "Seal_").unwrap(), 1);
    // Whatever may still reach them, the widget and its value hold nothing of the signature.
    let widget = doc.object(ObjId::new(5)).unwrap().unwrap();
    let widget = widget.as_dict().unwrap();
    assert!(!widget.contains_key(b"V") && !widget.contains_key(b"AP"));
    assert_eq!(doc.object(ObjId::new(6)).unwrap(), Some(Object::Null));
    let pdf = saved(&doc);
    assert!(
        !holds_value(&pdf),
        "the signature's value is still in the file"
    );
    for left in [&b"Signed by the signer"[..], b"(Seal_1)", b"Signature box"] {
        assert!(
            !holds(&pdf, left),
            "{} is still in the file",
            String::from_utf8_lossy(left)
        );
    }
    let doc = open(pdf);
    let root = resolved(&doc, catalog(&doc).get(b"StructTreeRoot")).unwrap();
    let root = root.as_dict().unwrap();
    let Some(Object::Array(kids)) = resolved(&doc, root.get(b"K")) else {
        panic!("the root lost its kids");
    };
    assert_eq!(kids.len(), 1);
    let text = resolved(&doc, kids.first()).unwrap();
    assert_eq!(
        text.as_dict().unwrap().get(b"S").and_then(Object::as_name),
        Some(&b"P"[..])
    );
    let tree = resolved(&doc, root.get(b"ParentTree")).unwrap();
    assert_eq!(count(&doc, tree.as_dict().unwrap(), b"Nums"), 2);
    assert_eq!(count(&doc, &page(&doc), b"Annots"), 0);
}

#[test]
fn a_signature_field_without_a_name_of_its_own_counts_and_goes_with_an_empty_prefix() {
    let sig = signature();
    let ours = merged("Seal_1", Some(7));
    // Object 6: a signed signature field merged with its widget, without `/T`.
    let data = document(
        "/AcroForm 4 0 R /DSS 9 0 R",
        "/Annots [5 0 R 6 0 R]",
        &[
            "<< /Fields [5 0 R 6 0 R] /SigFlags 3 >>",
            &ours,
            "<< /Type /Annot /Subtype /Widget /FT /Sig /V 8 0 R /Rect [0 0 0 0] /P 3 0 R >>",
            &sig,
            &sig,
            "<< /Type /DSS /Certs [] >>",
        ],
    );
    let mut doc = open(data);
    assert_eq!(remove_signatures(&mut doc, "Seal_").unwrap(), 1);
    // The field without a name is still signed: the validation data and the flags stay.
    let kept = open(saved(&doc));
    assert!(catalog(&kept).contains_key(b"DSS"));
    assert_eq!(
        form(&kept).get(b"SigFlags").and_then(Object::as_i64),
        Some(3)
    );
    assert_eq!(remove_signatures(&mut doc, "").unwrap(), 1);
    let pdf = saved(&doc);
    assert!(!holds_value(&pdf));
    let doc = open(pdf);
    assert!(!catalog(&doc).contains_key(b"DSS"));
    let form = form(&doc);
    assert_eq!(count(&doc, &form, b"Fields"), 0);
    assert!(!form.contains_key(b"SigFlags"));
}

#[test]
fn a_signature_a_parent_hands_down_goes_with_the_last_field_that_holds_it() {
    let sig = signature();
    // Object 6, `Group.Seal`, holds the certification its only kid, the field `_1` (7), holds
    // through it; `Group` (5) has no other kid.
    let data = document(
        "/AcroForm 4 0 R /Perms << /DocMDP 8 0 R >> /DSS 9 0 R",
        "/Annots [7 0 R]",
        &[
            "<< /Fields [5 0 R] /SigFlags 3 >>",
            "<< /T (Group) /Kids [6 0 R] >>",
            "<< /T (Seal) /FT /Sig /Parent 5 0 R /V 8 0 R /Kids [7 0 R] >>",
            "<< /Type /Annot /Subtype /Widget /T (_1) /Parent 6 0 R /Rect [10 10 110 30] \
             /P 3 0 R >>",
            &sig,
            "<< /Type /DSS /Certs [] >>",
        ],
    );
    let mut doc = open(data);
    assert_eq!(remove_signatures(&mut doc, "Group.Seal._").unwrap(), 1);
    let pdf = saved(&doc);
    assert!(
        !holds_value(&pdf),
        "the signature handed down is still in the file"
    );
    let doc = open(pdf);
    let catalog = catalog(&doc);
    assert!(!catalog.contains_key(b"Perms") && !catalog.contains_key(b"DSS"));
    let form = form(&doc);
    assert_eq!(count(&doc, &form, b"Fields"), 0);
    assert!(!form.contains_key(b"SigFlags"));
    assert_eq!(count(&doc, &page(&doc), b"Annots"), 0);
}

#[test]
fn a_parent_that_keeps_other_kids_keeps_the_signature_it_hands_down() {
    let sig = signature();
    // `Seal` (5) hands its value down to `_1` (6) and `_2` (7).
    let data = document(
        "/AcroForm 4 0 R /DSS 9 0 R",
        "/Annots [6 0 R 7 0 R]",
        &[
            "<< /Fields [5 0 R] /SigFlags 3 >>",
            "<< /T (Seal) /FT /Sig /V 8 0 R /Kids [6 0 R 7 0 R] >>",
            "<< /Type /Annot /Subtype /Widget /T (_1) /Parent 5 0 R /Rect [10 10 110 30] \
             /P 3 0 R >>",
            "<< /Type /Annot /Subtype /Widget /T (_2) /Parent 5 0 R /Rect [10 40 110 60] \
             /P 3 0 R >>",
            &sig,
            "<< /Type /DSS /Certs [] >>",
        ],
    );
    let mut doc = open(data);
    assert_eq!(remove_signatures(&mut doc, "Seal._1").unwrap(), 1);
    let pdf = saved(&doc);
    // `_2` still holds the signature: it stays, with the validation data and the flags.
    assert!(holds_value(&pdf));
    let doc = open(pdf);
    assert!(catalog(&doc).contains_key(b"DSS"));
    let form = form(&doc);
    assert_eq!(form.get(b"SigFlags").and_then(Object::as_i64), Some(3));
    let parent = resolved(&doc, form.get(b"Fields"))
        .and_then(|fields| resolved(&doc, fields.as_array().unwrap().first()))
        .unwrap();
    assert_eq!(count(&doc, parent.as_dict().unwrap(), b"Kids"), 1);
    assert_eq!(count(&doc, &page(&doc), b"Annots"), 1);
}
