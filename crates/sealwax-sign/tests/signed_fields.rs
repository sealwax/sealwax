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

#[test]
fn a_signature_two_named_kids_hold_is_listed_for_each_and_checked_once() {
    let pdf = form(&[
        "<< /FT /Sig /T (Seal) /V 7 0 R /Kids [5 0 R 6 0 R] >>",
        "<< /Type /Annot /Subtype /Widget /T (a) /Parent 4 0 R /Rect [0 0 0 0] /P 3 0 R >>",
        "<< /Type /Annot /Subtype /Widget /T (b) /Parent 4 0 R /Rect [0 0 0 0] /P 3 0 R >>",
        "<< /Type /Sig /Filter /Adobe.PPKLite /SubFilter /ETSI.CAdES.detached \
         /ByteRange [0 10 20 30] /Contents <00> >>",
    ]);
    let mut checks = verify_signatures(&pdf).unwrap();
    checks.sort_by(|a, b| a.field.cmp(&b.field));
    let fields: Vec<&str> = checks.iter().map(|check| check.field.as_str()).collect();
    assert_eq!(fields, ["Seal.a", "Seal.b"]);
    assert_eq!(checks[0].integrity, checks[1].integrity);
    assert_eq!(signed_fields(&pdf), 2);
}

#[test]
fn nothing_is_signed_over_a_broken_signature_a_parent_hands_down() {
    let pdf = form(&[
        "<< /FT /Sig /T (Seal) /V 6 0 R /Kids [5 0 R] >>",
        "<< /Type /Annot /Subtype /Widget /T (1) /Parent 4 0 R /Rect [0 0 0 0] /P 3 0 R >>",
        "<< /Type /Sig /Filter /Adobe.PPKLite /SubFilter /ETSI.CAdES.detached \
         /ByteRange [0 10 20 30] /Contents <00> >>",
    ]);
    let signer = TestSigner::new();
    assert!(matches!(
        sign(&pdf, &signer, &Options::new("Next", Kind::Approval), None),
        Err(Error::BrokenSignature { .. })
    ));
}

#[test]
fn a_signature_field_whose_kid_is_itself_refuses_a_certification() {
    let pdf = form(&[
        "<< /Type /Annot /Subtype /Widget /FT /Sig /T (Seal) /V 5 0 R /Kids [4 0 R] \
         /Rect [0 0 0 0] /P 3 0 R >>",
        "<< /Type /Sig /Filter /Adobe.PPKLite /SubFilter /ETSI.CAdES.detached \
         /ByteRange [0 10 20 30] /Contents <00> >>",
    ]);
    assert_eq!(verify_signatures(&pdf).unwrap().len(), 1);
    let signer = TestSigner::new();
    assert!(matches!(
        sign(&pdf, &signer, &certification(), None),
        Err(Error::NotFirstSignature)
    ));
}

#[test]
fn a_field_tree_deeper_than_sealwax_reads_is_refused_not_signed_over() {
    // Forty nodes down from the field 4, the last one signed with the signature 3 + 42.
    let mut objects: Vec<String> = (0..40)
        .map(|level| {
            let parent = if level == 0 {
                String::new()
            } else {
                format!("/Parent {} 0 R", 3 + level)
            };
            format!("<< /T (n{level}) {parent} /Kids [{} 0 R] >>", 5 + level)
        })
        .collect();
    objects.push("<< /FT /Sig /T (Seal) /V 45 0 R /Parent 43 0 R >>".to_owned());
    objects.push(
        "<< /Type /Sig /Filter /Adobe.PPKLite /SubFilter /ETSI.CAdES.detached \
         /ByteRange [0 10 20 30] /Contents <00> >>"
            .to_owned(),
    );
    let bodies: Vec<&str> = objects.iter().map(String::as_str).collect();
    let pdf = form(&bodies);
    assert!(verify_signatures(&pdf).is_err());
    let signer = TestSigner::new();
    assert!(sign(&pdf, &signer, &certification(), None).is_err());
}

#[test]
fn a_kid_listed_two_thousand_times_is_one_field_and_a_signature_goes_beside_it() {
    // The field 4, with a long name, lists its kid 5 two thousand times: the kid is one field,
    // read once, its name built once.
    let name = "N".repeat(20_000);
    let kids = vec!["5 0 R"; 2000].join(" ");
    let parent = format!("<< /FT /Tx /T ({name}) /Kids [{kids}] >>");
    let pdf = form(&[&parent, "<< /T (a) /Parent 4 0 R >>"]);
    let signer = TestSigner::new();
    let signed = sign(&pdf, &signer, &Options::new("Seal", Kind::Approval), None).unwrap();
    assert_eq!(verify_signatures(&signed.pdf).unwrap().len(), 1);
}

#[test]
fn a_form_whose_names_take_more_than_sealwax_keeps_is_refused_not_signed() {
    // A name of one MiB over twenty kids: each kid's full name carries it, 21 MiB in all.
    let name = "N".repeat(1 << 20);
    let kids: Vec<String> = (5..25).map(|n| format!("{n} 0 R")).collect();
    let parent = format!("<< /T ({name}) /Kids [{}] >>", kids.join(" "));
    let fields: Vec<String> = (5..25)
        .map(|n| format!("<< /FT /Tx /T (k{n}) /Parent 4 0 R >>"))
        .collect();
    let mut bodies = vec![parent.as_str()];
    bodies.extend(fields.iter().map(String::as_str));
    let pdf = form(&bodies);
    let signer = TestSigner::new();
    assert!(matches!(
        sign(&pdf, &signer, &Options::new("Seal", Kind::Approval), None),
        Err(Error::Pdf(sealwax_core::Error::LimitExceeded {
            what: "field_names"
        }))
    ));
}

#[test]
fn a_name_taken_under_a_node_with_neither_name_nor_type_is_refused() {
    // The field `f` under 5, a node with neither a name nor a type, under the unnamed top 4.
    let pdf = form(&[
        "<< /Kids [5 0 R] >>",
        "<< /Parent 4 0 R /Kids [6 0 R] >>",
        "<< /FT /Tx /T (f) /V (v) /Parent 5 0 R >>",
    ]);
    let signer = TestSigner::new();
    assert!(matches!(
        sign(&pdf, &signer, &Options::new("f", Kind::Approval), None),
        Err(Error::FieldExists(name)) if name == "f"
    ));
}

#[test]
fn a_name_a_widget_on_a_page_or_a_field_under_it_takes_is_refused() {
    use sealwax_core::{Dict, Name, Object};
    let signer = TestSigner::new();
    let refused = |pdf: &[u8], name: &str| {
        matches!(
            sign(pdf, &signer, &Options::new(name, Kind::Approval), None),
            Err(Error::FieldExists(_))
        )
    };
    // A field named with a period: `a` has fields under it.
    assert!(refused(&form(&["<< /FT /Tx /T (a.b) >>"]), "a"));
    // A widget on the page, of a field `f` the form does not list.
    let mut doc =
        Document::open(form(&["<< /FT /Tx /T (other) >>"]), &OpenOptions::default()).unwrap();
    let mut widget = Dict::new();
    widget.insert("Type", Name::from("Annot"));
    widget.insert("Subtype", Name::from("Widget"));
    widget.insert("FT", Name::from("Tx"));
    widget.insert("T", Object::String(b"f".to_vec()));
    let widget = doc.add_object(Object::Dict(widget)).unwrap();
    let page = doc.page_ids()[0].unwrap();
    let Some(Object::Dict(mut dict)) = doc.object(page).unwrap() else {
        panic!("the page");
    };
    dict.insert("Annots", vec![Object::Ref(widget)]);
    doc.set_object(page, Object::Dict(dict));
    let pdf = doc.save(&sealwax_core::SaveOptions::default()).unwrap();
    assert!(refused(&pdf, "f"));
    assert!(!refused(&pdf, "g"));
}
