//! Each operation that takes annotations out of the pages takes them out of a tagged document's
//! structure tree too: after a full save, nothing of them is left in the file, and no object
//! reference of the tree leads to an annotation no page lists.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashSet;

use sealwax_annots::{
    ApplyOptions, TemplateOptions, apply_redactions, apply_xfdf_with, clear_template, flatten,
    flatten_fields,
};
use sealwax_core::{Document, ObjId, Object, OpenOptions, SaveOptions, XrefFormat};
use sealwax_text::RedactOptions;

/// The author of the comment (object 6), the name of the field (8), the address of the link
/// under the redaction mark (9), and of the link elsewhere (7).
const COMMENT: &str = "COMMENT-AUTHOR";
const FIELD: &str = "FIELD-NAME";
const LINK_UNDER_MARK: &str = "LINK-UNDER-MARK";
const LINK: &str = "LINK-KEPT";

fn stream(data: &str) -> String {
    format!("<< /Length {} >>\nstream\n{data}\nendstream", data.len())
}

/// A tagged page holding a comment, a link, a text field, a link under a redaction mark, and the
/// mark; the structure tree ties each but the mark through an `/OBJR`.
fn tagged() -> Document {
    let objects = vec![
        "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 11 0 R /MarkInfo << /Marked true >> \
         /AcroForm << /Fields [8 0 R] /DA (/Helv 0 Tf 0 g) >> >>"
            .to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R >> >> /Annots [6 0 R 7 0 R 8 0 R 9 0 R 10 0 R] \
         /StructParents 9 >>"
            .to_owned(),
        stream("BT /F1 12 Tf 72 700 Td (Hello world) Tj ET"),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
            .to_owned(),
        format!(
            "<< /Type /Annot /Subtype /FreeText /Rect [72 600 200 620] /Contents (A note) \
             /T ({COMMENT}) /DA (/Helv 9 Tf 0 g) /F 4 /StructParent 0 >>"
        ),
        format!(
            "<< /Type /Annot /Subtype /Link /Rect [72 100 200 120] \
             /A << /S /URI /URI (https://example.org/{LINK}) >> /StructParent 1 >>"
        ),
        format!(
            "<< /Type /Annot /Subtype /Widget /FT /Tx /T ({FIELD}) /V (a value) \
             /Rect [300 400 450 420] /F 4 /StructParent 2 >>"
        ),
        format!(
            "<< /Type /Annot /Subtype /Link /Rect [310 692 330 708] \
             /A << /S /URI /URI (https://example.org/{LINK_UNDER_MARK}) >> /StructParent 3 >>"
        ),
        "<< /Type /Annot /Subtype /Redact /Rect [100 685 460 715] /IC [0 0 0] \
         /QuadPoints [100 715 460 715 100 685 460 685] >>"
            .to_owned(),
        "<< /Type /StructTreeRoot /K [12 0 R 13 0 R 14 0 R 15 0 R] \
         /ParentTree << /Nums [0 12 0 R 1 13 0 R 2 14 0 R 3 15 0 R] >> >>"
            .to_owned(),
        "<< /Type /StructElem /S /Annot /P 11 0 R /K << /Type /OBJR /Obj 6 0 R >> >>".to_owned(),
        "<< /Type /StructElem /S /Link /P 11 0 R /K << /Type /OBJR /Obj 7 0 R >> >>".to_owned(),
        "<< /Type /StructElem /S /Form /P 11 0 R /K << /Type /OBJR /Obj 8 0 R >> >>".to_owned(),
        "<< /Type /StructElem /S /Link /P 11 0 R /K << /Type /OBJR /Obj 9 0 R >> >>".to_owned(),
    ];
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

fn saved(doc: &Document) -> Vec<u8> {
    doc.save(&SaveOptions::default().xref(XrefFormat::Table))
        .unwrap()
}

fn holds(pdf: &[u8], text: &str) -> bool {
    pdf.windows(text.len())
        .any(|window| window == text.as_bytes())
}

fn resolved(doc: &Document, value: Option<&Object>) -> Option<Object> {
    match value? {
        Object::Ref(id) => doc.object(*id).unwrap(),
        other => Some(other.clone()),
    }
}

/// The annotations `/Obj` of an `/OBJR` of the structure tree leads to: listed by a page, and
/// not.
fn tied(doc: &Document) -> (usize, usize) {
    let mut listed = HashSet::new();
    for page in doc.page_ids().into_iter().flatten() {
        let page = doc.object(page).unwrap().unwrap();
        if let Some(Object::Array(items)) = resolved(doc, page.as_dict().unwrap().get(b"Annots")) {
            listed.extend(items.iter().filter_map(Object::as_ref_id));
        }
    }
    let catalog = doc.object(doc.catalog_id()).unwrap().unwrap();
    let root = resolved(doc, catalog.as_dict().unwrap().get(b"StructTreeRoot")).unwrap();
    let mut counts = (0, 0);
    let mut stack: Vec<Object> = root
        .as_dict()
        .unwrap()
        .get(b"K")
        .into_iter()
        .cloned()
        .collect();
    while let Some(kid) = stack.pop() {
        match resolved(doc, Some(&kid)) {
            Some(Object::Array(items)) => stack.extend(items),
            Some(Object::Dict(dict)) => {
                if let Some(target) = dict.get(b"Obj").and_then(Object::as_ref_id) {
                    count(&mut counts, &listed, target);
                } else if let Some(kids) = dict.get(b"K") {
                    stack.push(kids.clone());
                }
            }
            _ => {}
        }
    }
    counts
}

fn count(counts: &mut (usize, usize), listed: &HashSet<ObjId>, target: ObjId) {
    if listed.contains(&target) {
        counts.0 += 1;
    } else {
        counts.1 += 1;
    }
}

/// `doc` saved: none of `gone` is in the file, all of `kept` is, and the structure tree ties
/// `tied_left` annotations, every one listed by a page.
fn check(doc: &Document, gone: &[&str], kept: &[&str], tied_left: usize) {
    let pdf = saved(doc);
    for text in gone {
        assert!(!holds(&pdf, text), "{text} is still in the file");
    }
    for text in kept {
        assert!(holds(&pdf, text), "{text} is no longer in the file");
    }
    let doc = Document::open(pdf, &OpenOptions::default()).unwrap();
    assert_eq!(tied(&doc), (tied_left, 0));
}

#[test]
fn the_tagged_document_ties_all_four_before_anything_is_taken_out() {
    let doc = tagged();
    check(&doc, &[], &[COMMENT, FIELD, LINK, LINK_UNDER_MARK], 4);
}

#[test]
fn flattening_unties_the_comment_and_the_field_and_keeps_the_links() {
    let mut doc = tagged();
    flatten(&mut doc).unwrap();
    check(&doc, &[COMMENT, FIELD], &[LINK, LINK_UNDER_MARK], 2);
}

#[test]
fn flattening_the_fields_unties_the_field_alone() {
    let mut doc = tagged();
    flatten_fields(&mut doc).unwrap();
    check(&doc, &[FIELD], &[COMMENT, LINK, LINK_UNDER_MARK], 3);
}

#[test]
fn an_xfdf_applied_over_the_annotations_taken_out_unties_them() {
    let mut doc = tagged();
    let xfdf = "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\
                <xfdf xmlns=\"http://ns.adobe.com/xfdf/\" xml:space=\"preserve\"><fields /></xfdf>";
    let options = ApplyOptions::new().remove_annotations(true);
    apply_xfdf_with(&mut doc, xfdf, &options, |_| None).unwrap();
    check(&doc, &[COMMENT, FIELD], &[LINK, LINK_UNDER_MARK], 2);
}

#[test]
fn applying_the_redactions_unties_the_link_under_the_mark_and_what_was_flattened() {
    let mut doc = tagged();
    let applied = apply_redactions(&mut doc, &RedactOptions::default()).unwrap();
    assert_eq!(applied.links_removed, 1);
    check(&doc, &[COMMENT, FIELD, LINK_UNDER_MARK], &[LINK], 1);
}

#[test]
fn clearing_a_template_unties_the_comment_and_keeps_the_field() {
    let mut doc = tagged();
    let cleared = clear_template(&mut doc, &TemplateOptions::new("Template")).unwrap();
    // The comment and the redaction mark, which a person added too.
    assert_eq!(cleared.annotations_removed, 2);
    check(&doc, &[COMMENT], &[FIELD, LINK, LINK_UNDER_MARK], 3);
}
