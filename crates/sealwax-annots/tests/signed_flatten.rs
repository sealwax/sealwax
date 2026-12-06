//! A signed document whose form goes, by flattening or by taking its annotations out: the
//! catalog loses the form, the signature permissions and the validation data, and an
//! incremental save, which would keep them in the bytes the document was opened from, is refused.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use sealwax_annots::{
    ApplyOptions, TemplateOptions, apply_redactions, apply_xfdf, apply_xfdf_with, clear_template,
    flatten, flatten_fields, remove_signatures,
};
use sealwax_core::{Dict, Document, ObjId, Object, OpenOptions, SaveOptions, XrefFormat};
use sealwax_text::RedactOptions;

/// What the signature (object 7), the usage rights signature (9) and the validation data (10)
/// hold, each found again in a file that keeps them.
const SIGNATURE: &str = "SIGNATURE-VALUE";
const USAGE_RIGHTS: &str = "USAGE-RIGHTS-VALUE";
const CERTIFICATE: &str = "SIGNER-CERTIFICATE";
/// What the appearance of the signature (object 14) shows.
const APPEARANCE: &str = "SIGNED-BY-APPEARANCE";

const XFDF: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\
                    <xfdf xmlns=\"http://ns.adobe.com/xfdf/\" xml:space=\"preserve\"><fields /></xfdf>";

fn stream(data: &str) -> String {
    format!("<< /Length {} >>\nstream\n{data}\nendstream", data.len())
}

fn build(objects: &[String]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (index, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", index + 1).as_bytes());
    }
    let xref = out.len();
    let size = objects.len() + 1;
    out.extend_from_slice(format!("xref\n0 {size}\n0000000000 65535 f \n").as_bytes());
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
    );
    out
}

/// A certified one-page document: the signature field 6 holds the signature 7, the catalog's
/// `/Perms` names it and a usage rights signature (9), and its `/DSS` (10) holds a certificate.
/// A redaction mark (8) covers nothing. `catalog` adds to the catalog.
fn certified(catalog: &str) -> Document {
    let objects = vec![
        format!(
            "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [6 0 R] /SigFlags 3 >> \
             /Perms << /DocMDP 7 0 R /UR3 9 0 R >> /DSS 10 0 R {catalog} >>"
        ),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R >> >> /Annots [6 0 R 8 0 R] /StructParents 9 >>"
            .to_owned(),
        stream("BT /F1 12 Tf 72 700 Td (Hello world) Tj ET"),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
            .to_owned(),
        "<< /Type /Annot /Subtype /Widget /FT /Sig /T (Seal_1) /V 7 0 R /Rect [10 10 110 30] \
         /P 3 0 R /F 132 /StructParent 0 /AP << /N 14 0 R >> >>"
            .to_owned(),
        format!(
            "<< /Type /Sig /Filter /Adobe.PPKLite /SubFilter /ETSI.CAdES.detached \
             /ByteRange [0 10 20 30] /Contents ({SIGNATURE}) >>"
        ),
        "<< /Type /Annot /Subtype /Redact /Rect [500 10 590 20] >>".to_owned(),
        format!(
            "<< /Type /Sig /Filter /Adobe.PPKLite /SubFilter /adbe.pkcs7.detached \
             /ByteRange [0 10 20 30] /Contents ({USAGE_RIGHTS}) >>"
        ),
        "<< /Certs [11 0 R] >>".to_owned(),
        stream(CERTIFICATE),
        "<< /Type /StructTreeRoot /K [13 0 R] /ParentTree << /Nums [0 13 0 R] >> >>".to_owned(),
        "<< /Type /StructElem /S /Form /P 12 0 R /K << /Type /OBJR /Obj 6 0 R >> >>".to_owned(),
        format!(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 100 20] /Length {} >>\nstream\n\
             BT ({APPEARANCE}) Tj ET\nendstream",
            APPEARANCE.len() + 11
        ),
    ];
    Document::open(build(&objects), &OpenOptions::default()).unwrap()
}

/// A one-page document whose form lists the field 4 on the page, with `catalog` added to the
/// catalog and `objects` from 5 on.
fn form(catalog: &str, field: &str, objects: &[&str]) -> Document {
    let mut all = vec![
        format!("<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] >> {catalog} >>"),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Annots [4 0 R] >>".to_owned(),
        field.to_owned(),
    ];
    all.extend(objects.iter().map(|object| (*object).to_owned()));
    Document::open(build(&all), &OpenOptions::default()).unwrap()
}

/// The signature permissions of the saved `pdf`, whose catalog is `catalog`.
fn perms(catalog: &Dict, pdf: &[u8]) -> Option<Dict> {
    let doc = Document::open(pdf.to_vec(), &OpenOptions::default()).unwrap();
    match catalog.get(b"Perms") {
        Some(Object::Ref(id)) => doc.object(*id).unwrap().and_then(|o| o.as_dict().cloned()),
        Some(Object::Dict(perms)) => Some(perms.clone()),
        _ => None,
    }
}

fn saved(doc: &Document) -> Vec<u8> {
    doc.save(&SaveOptions::default().xref(XrefFormat::Table))
        .unwrap()
}

fn holds(pdf: &[u8], text: &str) -> bool {
    pdf.windows(text.len())
        .any(|window| window == text.as_bytes())
}

fn catalog(pdf: Vec<u8>) -> Dict {
    let doc = Document::open(pdf, &OpenOptions::default()).unwrap();
    match doc.object(doc.catalog_id()).unwrap() {
        Some(Object::Dict(catalog)) => catalog,
        other => panic!("no catalog: {other:?}"),
    }
}

/// `doc` saved in full keeps neither the form, nor the signature permissions, nor the validation
/// data, nor what they held; and it cannot be saved incrementally.
fn check(doc: &Document) {
    let pdf = saved(doc);
    for text in [SIGNATURE, USAGE_RIGHTS, CERTIFICATE] {
        assert!(!holds(&pdf, text), "{text} is still in the file");
    }
    let catalog = catalog(pdf);
    for key in [&b"AcroForm"[..], b"Perms", b"DSS"] {
        assert!(
            !catalog.contains_key(key),
            "{} is still in the catalog",
            String::from_utf8_lossy(key)
        );
    }
    assert!(doc.is_redacted());
    assert!(doc.save_incremental().is_err());
}

#[test]
fn a_signed_document_flattened_keeps_neither_its_lock_nor_its_validation_data() {
    let mut doc = certified("");
    flatten(&mut doc).unwrap();
    check(&doc);
}

#[test]
fn flattening_the_fields_alone_takes_them_too() {
    let mut doc = certified("");
    flatten_fields(&mut doc).unwrap();
    check(&doc);
}

#[test]
fn an_xfdf_applied_and_flattened_takes_them_too() {
    let mut doc = certified("");
    apply_xfdf(&mut doc, XFDF, true).unwrap();
    check(&doc);
}

#[test]
fn annotations_removed_from_a_signed_document_take_its_validation_data_with_them() {
    let mut doc = certified("");
    let options = ApplyOptions::new().remove_annotations(true);
    apply_xfdf_with(&mut doc, XFDF, &options, |_| None).unwrap();
    check(&doc);
}

#[test]
fn applying_redactions_takes_them_too() {
    let mut doc = certified("");
    apply_redactions(&mut doc, &RedactOptions::default()).unwrap();
    check(&doc);
}

#[test]
fn a_tagged_signed_document_flattened_keeps_no_signature_value_its_structure_reaches() {
    let mut doc = certified("/StructTreeRoot 12 0 R /MarkInfo << /Marked true >>");
    flatten(&mut doc).unwrap();
    check(&doc);
}

#[test]
fn an_unsigned_form_flattened_can_still_be_saved_incrementally() {
    let objects = vec![
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] >> >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Annots [4 0 R] >>".to_owned(),
        "<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /V (a value) /Rect [10 10 110 30] \
         /P 3 0 R /F 4 >>"
            .to_owned(),
    ];
    let mut doc = Document::open(build(&objects), &OpenOptions::default()).unwrap();
    flatten(&mut doc).unwrap();
    assert!(!doc.is_redacted());
    assert!(doc.save_incremental().is_ok());
    assert!(!catalog(saved(&doc)).contains_key(b"AcroForm"));
}

#[test]
fn an_approval_alone_flattened_is_signature_data_too() {
    // No `/Perms` nor `/DSS`: the field 4 holds the signature 5 alone.
    let objects = vec![
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] /SigFlags 3 >> >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Annots [4 0 R] >>".to_owned(),
        "<< /Type /Annot /Subtype /Widget /FT /Sig /T (Approval) /V 5 0 R /Rect [10 10 110 30] \
         /P 3 0 R /F 132 >>"
            .to_owned(),
        format!("<< /Type /Sig /ByteRange [0 10 20 30] /Contents ({SIGNATURE}) >>"),
    ];
    let mut doc = Document::open(build(&objects), &OpenOptions::default()).unwrap();
    flatten(&mut doc).unwrap();
    assert!(doc.is_redacted());
    assert!(!holds(&saved(&doc), SIGNATURE));
}

#[test]
fn a_template_made_from_a_signed_document_keeps_none_of_its_signatures() {
    let mut doc = certified("");
    clear_template(&mut doc, &TemplateOptions::new("Template")).unwrap();
    assert!(doc.is_redacted());
    let pdf = saved(&doc);
    for text in [SIGNATURE, CERTIFICATE, APPEARANCE] {
        assert!(!holds(&pdf, text), "{text} is still in the file");
    }
    let catalog = catalog(pdf.clone());
    assert!(!catalog.contains_key(b"DSS"));
    // The form stays, empty, and so do the usage rights over it.
    let perms = perms(&catalog, &pdf).unwrap();
    assert!(!perms.contains_key(b"DocMDP") && perms.contains_key(b"UR3"));
}

#[test]
fn removing_the_signatures_keeps_the_usage_rights_over_the_form_that_stays() {
    let mut doc = certified("");
    assert_eq!(remove_signatures(&mut doc, "Seal_").unwrap(), 1);
    let pdf = saved(&doc);
    let catalog = catalog(pdf.clone());
    let perms = perms(&catalog, &pdf).unwrap();
    assert!(!perms.contains_key(b"DocMDP") && perms.contains_key(b"UR3"));
    assert!(holds(&pdf, USAGE_RIGHTS));
}

#[test]
fn a_signature_a_form_action_still_names_is_written_over() {
    // The link 6, which flattening keeps, resets the signature field 4 by reference.
    let mut doc = form(
        "",
        "<< /Type /Annot /Subtype /Widget /FT /Sig /T (Seal) /V 5 0 R /Rect [10 10 110 30] \
         /P 3 0 R /F 4 >>",
        &[
            &format!("<< /Type /Sig /ByteRange [0 10 20 30] /Contents ({SIGNATURE}) >>"),
            "<< /Type /Annot /Subtype /Link /Rect [200 10 300 30] \
             /A << /S /ResetForm /Fields [4 0 R] >> >>",
        ],
    );
    let page = doc.page_ids()[0].unwrap();
    let Some(Object::Dict(mut dict)) = doc.object(page).unwrap() else {
        panic!("no page");
    };
    let annots = vec![Object::Ref(ObjId::new(4)), Object::Ref(ObjId::new(6))];
    dict.insert("Annots", Object::Array(annots));
    doc.set_object(page, Object::Dict(dict));
    flatten(&mut doc).unwrap();
    assert!(!holds(&saved(&doc), SIGNATURE));
}

#[test]
fn usage_rights_alone_flattened_leave_the_incremental_save() {
    // Reader extensions, nobody signed: the usage rights hold the issuing application's
    // certificate.
    let mut doc = form(
        "/Perms << /UR3 5 0 R >>",
        "<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /Rect [10 10 110 30] /P 3 0 R /F 4 >>",
        &[&format!(
            "<< /Type /Sig /ByteRange [0 10 20 30] /Contents ({USAGE_RIGHTS}) >>"
        )],
    );
    flatten(&mut doc).unwrap();
    assert!(!doc.is_redacted());
    assert!(doc.save_incremental().is_ok());
    assert!(!catalog(saved(&doc)).contains_key(b"Perms"));
}

#[test]
fn validation_data_alone_flattened_is_signature_data() {
    let mut doc = form(
        "/DSS << /Certs [5 0 R] >>",
        "<< /Type /Annot /Subtype /Widget /FT /Sig /T (Seal) /Rect [10 10 110 30] /P 3 0 R /F 4 >>",
        &[&stream(CERTIFICATE)],
    );
    flatten(&mut doc).unwrap();
    assert!(doc.is_redacted());
    assert!(!holds(&saved(&doc), CERTIFICATE));
}
