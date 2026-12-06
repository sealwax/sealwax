//! A signature field is signed by the rule of `Document::signature_fields`: verifying lists the
//! fields it reads, and a certification is refused over them alone.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use sealwax_core::{Document, OpenOptions};
use sealwax_sign::{Error, Kind, Options, sign, verify_signatures};

use common::{TestSigner, document};

/// A one-page document whose form lists the field 4, the objects from 4 on being `objects`, saved
/// in full as sealwax writes what it signs.
fn form(objects: &[&str]) -> Vec<u8> {
    let mut bodies = vec![
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] /SigFlags 3 >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>",
    ];
    bodies.extend_from_slice(objects);
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (index, body) in bodies.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", index + 1).as_bytes());
    }
    let xref = out.len();
    let size = bodies.len() + 1;
    out.extend_from_slice(format!("xref\n0 {size}\n0000000000 65535 f \n").as_bytes());
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
    );
    let doc = Document::open(out, &OpenOptions::default()).unwrap();
    doc.save(&sealwax_core::SaveOptions::default()).unwrap()
}

fn signed_fields(pdf: &[u8]) -> usize {
    Document::open(pdf.to_vec(), &OpenOptions::default())
        .unwrap()
        .metadata()
        .signed_signature_fields
}

fn certification() -> Options {
    let mut options = Options::new("Certification", Kind::certification());
    // The signature below signs nothing: only the refusal of a certification is looked at.
    options.allow_broken_signatures = true;
    options
}

#[test]
fn a_signature_whose_type_a_parent_hands_down_is_listed_and_refuses_a_certification() {
    // The parent 4 is the signature field's type; its kid 5 holds the signature 6.
    let pdf = form(&[
        "<< /FT /Sig /T (Seal) /Kids [5 0 R] >>",
        "<< /Type /Annot /Subtype /Widget /T (1) /V 6 0 R /Parent 4 0 R /Rect [0 0 0 0] /P 3 0 R >>",
        "<< /Type /Sig /Filter /Adobe.PPKLite /SubFilter /ETSI.CAdES.detached \
         /ByteRange [0 10 20 30] /Contents <00> >>",
    ]);
    let checks = verify_signatures(&pdf).unwrap();
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0].field, "Seal.1");
    assert_eq!(signed_fields(&pdf), checks.len());
    let signer = TestSigner::new();
    assert!(matches!(
        sign(&pdf, &signer, &certification(), None),
        Err(Error::NotFirstSignature)
    ));
}

#[test]
fn a_value_that_is_no_signature_does_not_refuse_a_certification() {
    let pdf = form(&[
        "<< /Type /Annot /Subtype /Widget /FT /Sig /T (Seal) /V (not a signature) \
         /Rect [0 0 0 0] /P 3 0 R >>",
    ]);
    assert!(verify_signatures(&pdf).unwrap().is_empty());
    assert_eq!(signed_fields(&pdf), 0);
    let signer = TestSigner::new();
    let certified = sign(&pdf, &signer, &certification(), None).unwrap().pdf;
    assert_eq!(verify_signatures(&certified).unwrap().len(), 1);
}

#[test]
fn the_metadata_count_the_signatures_verifying_lists() {
    let signer = TestSigner::new();
    let certified = sign(
        &document(),
        &signer,
        &Options::new("A", Kind::certification()),
        None,
    )
    .unwrap()
    .pdf;
    let approved = sign(
        &certified,
        &signer,
        &Options::new("B", Kind::Approval),
        None,
    )
    .unwrap()
    .pdf;
    let twice = sign(&approved, &signer, &Options::new("C", Kind::Approval), None)
        .unwrap()
        .pdf;
    for (pdf, expected) in [(&certified, 1), (&approved, 2), (&twice, 3)] {
        let listed = verify_signatures(pdf).unwrap().len();
        assert_eq!(listed, expected);
        assert_eq!(signed_fields(pdf), listed);
    }
}
