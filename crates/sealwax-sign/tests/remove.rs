//! A certified document changed after it was signed: its certification taken out by name
//! (`sealwax_annots::remove_signatures`), the document saved in full, then certified again in a
//! field of the same name.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use sealwax_annots::{NewField, NewFieldKind, add_field, remove_signatures};
use sealwax_core::{Document, OpenOptions, SaveOptions, XrefFormat};
use sealwax_sign::{Error, Integrity, Kind, Options, SignatureKind, sign, verify_signatures};

use common::{TestSigner, document, signatures};

fn holds(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

fn hex(bytes: &[u8]) -> Vec<u8> {
    bytes
        .iter()
        .flat_map(|byte| format!("{byte:02X}").into_bytes())
        .collect()
}

/// `pdf` with a text field added in an incremental revision: changed after it was signed.
fn changed(pdf: Vec<u8>) -> Vec<u8> {
    let mut doc = Document::open(pdf, &OpenOptions::default()).unwrap();
    let field = NewField::new("note", NewFieldKind::Text, 0, [10.0, 10.0, 100.0, 30.0]);
    add_field(&mut doc, &field).unwrap();
    doc.save_incremental().unwrap()
}

#[test]
fn a_certified_document_changed_is_certified_again_once_its_certification_is_out() {
    let signer = TestSigner::new();
    let options = Options::new("AATL_Signature_1", Kind::certification());
    let certified = sign(&document(), &signer, &options, None).unwrap().pdf;
    let old = signatures(&certified, signer.public_key())
        .remove(0)
        .signer_info
        .signature
        .as_bytes()
        .to_vec();
    let changed = changed(certified);
    assert!(holds(&changed, &hex(&old)));
    // Its certification still there, the document cannot be certified again.
    assert!(matches!(
        sign(&changed, &signer, &options, None),
        Err(Error::FieldExists(_))
    ));

    let mut doc = Document::open(changed, &OpenOptions::default()).unwrap();
    assert_eq!(remove_signatures(&mut doc, "AATL_Signature_").unwrap(), 1);
    let cleared = doc
        .save(&SaveOptions::default().xref(XrefFormat::Table))
        .unwrap();
    assert!(!holds(&cleared, &hex(&old)) && !holds(&cleared, &old));
    assert!(verify_signatures(&cleared).unwrap().is_empty());

    let certified = sign(&cleared, &signer, &options, None).unwrap().pdf;
    let checks = verify_signatures(&certified).unwrap();
    assert_eq!(checks.len(), 1);
    assert!(checks[0].is_intact(), "{:?}", checks[0]);
    assert_eq!(checks[0].field, "AATL_Signature_1");
    assert_eq!(checks[0].kind, SignatureKind::Certification);
}

#[test]
fn a_signature_of_another_name_stays_and_the_full_save_breaks_it() {
    let signer = TestSigner::new();
    let ours = Options::new("AATL_Signature_1", Kind::certification());
    let certified = sign(&document(), &signer, &ours, None).unwrap().pdf;
    let theirs = Options::new("Visa", Kind::Approval);
    let approved = sign(&certified, &signer, &theirs, None).unwrap().pdf;

    let mut doc = Document::open(changed(approved), &OpenOptions::default()).unwrap();
    assert_eq!(remove_signatures(&mut doc, "AATL_Signature_").unwrap(), 1);
    let saved = doc.save(&SaveOptions::default()).unwrap();
    let checks = verify_signatures(&saved).unwrap();
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0].field, "Visa");
    assert!(matches!(checks[0].integrity, Integrity::Broken(_)));
    // Nothing is signed over a broken signature, and a certification must come first.
    let again = Options::new("AATL_Signature_2", Kind::Approval);
    assert!(matches!(
        sign(&saved, &signer, &again, None),
        Err(Error::BrokenSignature { .. })
    ));
    let mut certify = Options::new("AATL_Signature_1", Kind::certification());
    certify.allow_broken_signatures = true;
    assert!(matches!(
        sign(&saved, &signer, &certify, None),
        Err(Error::NotFirstSignature)
    ));
}
