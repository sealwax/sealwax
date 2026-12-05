//! The structure tree once annotations are out of the pages: the references to them go, the
//! elements that leaves without kids, and their entries in the parent tree.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::collections::BTreeMap;

use sealwax_core::{Dict, Document, Error, Object, OpenOptions, SaveOptions, XrefFormat};

/// The objects every test document starts from: the catalog (1, its structure tree root at 10
/// unless `root` says otherwise), the page (3) listing the link 5, the comment 4 no page lists
/// any more, and a form XObject (6); `objects` are added, or written over those of the same
/// number.
fn tagged(root: &str, objects: &[(u32, &str)]) -> Vec<u8> {
    let catalog = format!("<< /Type /Catalog /Pages 2 0 R {root} /MarkInfo << /Marked true >> >>");
    let base: Vec<(u32, &str)> = vec![
        (1, &catalog),
        (2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        (
            3,
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Annots [5 0 R] /StructParents 9 >>",
        ),
        (
            4,
            "<< /Type /Annot /Subtype /Text /Rect [0 0 10 10] /Contents (REMOVED-NOTE) /StructParent 1 >>",
        ),
        (
            5,
            "<< /Type /Annot /Subtype /Link /Rect [20 20 80 40] /StructParent 2 >>",
        ),
        (
            6,
            "<< /Type /XObject /Subtype /Form /BBox [0 0 1 1] /Length 0 >>\nstream\n\nendstream",
        ),
    ];
    let all: BTreeMap<u32, &str> = base.into_iter().chain(objects.iter().copied()).collect();
    let all: Vec<(u32, &str)> = all.into_iter().collect();
    common::pdf(&all, false)
}

fn open(data: Vec<u8>) -> Document {
    Document::open(data, &OpenOptions::default()).unwrap()
}

fn saved(doc: &Document) -> Vec<u8> {
    doc.save(&SaveOptions::default().xref(XrefFormat::Table))
        .unwrap()
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

fn resolved(doc: &Document, value: Option<&Object>) -> Option<Object> {
    match value? {
        Object::Ref(id) => doc.object(*id).unwrap(),
        other => Some(other.clone()),
    }
}

fn dict(doc: &Document, value: Option<&Object>) -> Dict {
    resolved(doc, value).unwrap().as_dict().unwrap().clone()
}

fn items(doc: &Document, value: Option<&Object>) -> Vec<Object> {
    match resolved(doc, value) {
        Some(Object::Array(items)) => items,
        other => panic!("not an array: {other:?}"),
    }
}

fn root(doc: &Document) -> Dict {
    let catalog = dict(doc, Some(&Object::Ref(doc.catalog_id())));
    dict(doc, catalog.get(b"StructTreeRoot"))
}

/// The structure element 11 ties the comment 4, 12 the link 5 next to its text; the parent tree
/// gives them for the annotations' keys 1 and 2, and the page's content for its key 9.
const ELEMENTS: [(u32, &str); 3] = [
    (
        11,
        "<< /Type /StructElem /S /Annot /P 10 0 R /Alt (ALT-OF-REMOVED) \
         /K << /Type /OBJR /Obj 4 0 R >> >>",
    ),
    (
        12,
        "<< /Type /StructElem /S /Link /P 10 0 R /Pg 3 0 R /K [0 << /Type /OBJR /Obj 5 0 R >>] >>",
    ),
    (20, "<< /Nums [1 11 0 R 2 12 0 R 9 [12 0 R]] >>"),
];

#[test]
fn a_reference_to_an_annotation_no_page_lists_goes_with_the_element_it_leaves_empty() {
    let mut objects = ELEMENTS.to_vec();
    objects.push((
        10,
        "<< /Type /StructTreeRoot /K [11 0 R 12 0 R] /ParentTree 20 0 R >>",
    ));
    let mut doc = open(tagged("/StructTreeRoot 10 0 R", &objects));
    assert_eq!(doc.untie_removed_annotations().unwrap(), 1);
    assert_eq!(doc.untie_removed_annotations().unwrap(), 0);
    let pdf = saved(&doc);
    assert!(
        !contains(&pdf, "REMOVED-NOTE"),
        "the comment is still in the file"
    );
    assert!(
        !contains(&pdf, "ALT-OF-REMOVED"),
        "its element is still in the file"
    );
    let doc = open(pdf);
    let root = root(&doc);
    let kids = items(&doc, root.get(b"K"));
    assert_eq!(kids.len(), 1);
    // The link stays listed: its element keeps its text and its reference.
    let link = dict(&doc, kids.first());
    assert_eq!(items(&doc, link.get(b"K")).len(), 2);
    let tree = dict(&doc, root.get(b"ParentTree"));
    let nums = items(&doc, tree.get(b"Nums"));
    assert_eq!(nums.len(), 4);
    assert_eq!(nums.first().and_then(Object::as_i64), Some(2));
}

#[test]
fn every_way_of_writing_a_kid_is_read_and_only_the_references_to_the_comment_go() {
    // The element 11 lists, in an array of its own (14): a marked-content identifier, a
    // marked-content reference, a reference to the comment in place, the same as an object of
    // its own (13), one to the form XObject, and an element in place holding only the comment.
    let objects = [
        (10, "<< /Type /StructTreeRoot /K [11 0 R] >>"),
        (
            11,
            "<< /Type /StructElem /S /Sect /P 10 0 R /Pg 3 0 R /K 14 0 R >>",
        ),
        (13, "<< /Type /OBJR /Obj 4 0 R >>"),
        (
            14,
            "[0 << /Type /MCR /MCID 1 >> << /Type /OBJR /Obj 4 0 R >> 13 0 R \
             << /Type /OBJR /Obj 6 0 R >> << /S /Span /K << /Type /OBJR /Obj 4 0 R >> >>]",
        ),
    ];
    let mut doc = open(tagged("/StructTreeRoot 10 0 R", &objects));
    assert_eq!(doc.untie_removed_annotations().unwrap(), 3);
    let pdf = saved(&doc);
    assert!(!contains(&pdf, "REMOVED-NOTE"));
    let doc = open(pdf);
    let section = dict(
        &doc,
        root(&doc).get(b"K").and_then(|kids| match kids {
            Object::Array(kids) => kids.first(),
            other => Some(other),
        }),
    );
    let kids = items(&doc, section.get(b"K"));
    assert_eq!(kids.len(), 3, "{kids:?}");
    assert_eq!(kids.first().and_then(Object::as_i64), Some(0));
    let xobject = kids.last().and_then(Object::as_dict).unwrap();
    assert!(matches!(
        resolved(&doc, xobject.get(b"Obj")),
        Some(Object::Stream(_))
    ));
}

#[test]
fn the_entries_go_from_a_parent_tree_of_nodes_in_place_and_of_their_own() {
    let mut objects = ELEMENTS[..2].to_vec();
    objects.extend([
        (
            10,
            "<< /Type /StructTreeRoot /K [11 0 R 12 0 R] /ParentTree \
             << /Kids [21 0 R << /Limits [9 9] /Nums [9 [12 0 R]] >>] >> >>",
        ),
        (21, "<< /Limits [1 2] /Nums 22 0 R >>"),
        (22, "[1 11 0 R 2 12 0 R]"),
    ]);
    let mut doc = open(tagged("/StructTreeRoot 10 0 R", &objects));
    assert_eq!(doc.untie_removed_annotations().unwrap(), 1);
    let doc = open(saved(&doc));
    let tree = dict(&doc, root(&doc).get(b"ParentTree"));
    let kids = items(&doc, tree.get(b"Kids"));
    let first = dict(&doc, kids.first());
    assert_eq!(items(&doc, first.get(b"Nums")).len(), 2);
    let second = dict(&doc, kids.last());
    assert_eq!(items(&doc, second.get(b"Nums")).len(), 2);
}

#[test]
fn elements_left_without_kids_go_up_the_tree_and_the_root_stays() {
    let objects = [
        (10, "<< /Type /StructTreeRoot /K 30 0 R >>"),
        (30, "<< /Type /StructElem /S /Sect /P 10 0 R /K [31 0 R] >>"),
        (
            31,
            "<< /Type /StructElem /S /Annot /P 30 0 R /K << /Type /OBJR /Obj 4 0 R >> >>",
        ),
    ];
    let mut doc = open(tagged("/StructTreeRoot 10 0 R", &objects));
    assert_eq!(doc.untie_removed_annotations().unwrap(), 1);
    let pdf = saved(&doc);
    assert!(!contains(&pdf, "/Sect") && !contains(&pdf, "REMOVED-NOTE"));
    let doc = open(pdf);
    let root = root(&doc);
    assert!(!root.contains_key(b"K"));
    assert_eq!(
        root.get(b"Type").and_then(Object::as_name),
        Some(&b"StructTreeRoot"[..])
    );
}

#[test]
fn a_root_written_in_the_catalog_is_rewritten_there() {
    let objects = [(
        11,
        "<< /Type /StructElem /S /Annot /K << /Type /OBJR /Obj 4 0 R >> >>",
    )];
    let mut doc = open(tagged(
        "/StructTreeRoot << /Type /StructTreeRoot /K [11 0 R] >>",
        &objects,
    ));
    assert_eq!(doc.untie_removed_annotations().unwrap(), 1);
    let pdf = saved(&doc);
    assert!(!contains(&pdf, "REMOVED-NOTE"));
    assert!(!root(&open(pdf)).contains_key(b"K"));
}

#[test]
fn a_document_without_a_tree_or_with_nothing_to_untie_is_left_as_it_was() {
    let plain = tagged("", &[]);
    let mut doc = open(plain.clone());
    assert_eq!(doc.untie_removed_annotations().unwrap(), 0);
    assert_eq!(doc.save_incremental().unwrap(), plain);
    // Only the link, which the page lists, is referenced.
    let objects = [
        (
            10,
            "<< /Type /StructTreeRoot /K [12 0 R] /ParentTree 20 0 R >>",
        ),
        ELEMENTS[1],
        (20, "<< /Nums [2 12 0 R 9 [12 0 R]] >>"),
    ];
    let kept = tagged("/StructTreeRoot 10 0 R", &objects);
    let mut doc = open(kept.clone());
    assert_eq!(doc.untie_removed_annotations().unwrap(), 0);
    assert_eq!(doc.save_incremental().unwrap(), kept);
}

#[test]
fn clearing_a_form_another_engine_flattened_unties_the_widgets_it_took_out() {
    // The engine painted the widget 7 and took it out of the page; its field still holds the
    // value, and the structure tree still reaches it.
    let objects = [
        (
            7,
            "<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /V (FLATTENED-VALUE) \
             /Rect [0 0 10 10] /StructParent 3 >>",
        ),
        (
            10,
            "<< /Type /StructTreeRoot /K [11 0 R] /ParentTree << /Nums [3 11 0 R] >> >>",
        ),
        (
            11,
            "<< /Type /StructElem /S /Form /P 10 0 R /K << /Type /OBJR /Obj 7 0 R >> >>",
        ),
    ];
    let catalog = "/StructTreeRoot 10 0 R /AcroForm << /Fields [7 0 R] >>";
    let mut doc = open(tagged(catalog, &objects));
    doc.clear_flattened_form().unwrap();
    let pdf = saved(&doc);
    assert!(
        !contains(&pdf, "FLATTENED-VALUE"),
        "the value is still in the file"
    );
}

#[test]
fn an_array_listed_from_itself_is_filtered_once_and_the_walk_ends() {
    // The array 14 lists two elements written in place whose kids are the array 14 itself, and
    // a reference to the comment: expanded at each level, it would be walked 2^32 times.
    let objects = [
        (10, "<< /Type /StructTreeRoot /K [11 0 R] >>"),
        (11, "<< /Type /StructElem /S /Sect /P 10 0 R /K 14 0 R >>"),
        (
            14,
            "[<< /S /Span /K 14 0 R >> << /S /Span /K 14 0 R >> << /Type /OBJR /Obj 4 0 R >>]",
        ),
    ];
    let mut doc = open(tagged("/StructTreeRoot 10 0 R", &objects));
    assert_eq!(doc.untie_removed_annotations().unwrap(), 1);
    let pdf = saved(&doc);
    assert!(!contains(&pdf, "REMOVED-NOTE"));
}

#[test]
fn a_parent_tree_listing_a_node_twice_and_itself_is_walked_once() {
    let mut objects = ELEMENTS[..2].to_vec();
    objects.extend([
        (
            10,
            "<< /Type /StructTreeRoot /K [11 0 R 12 0 R] /ParentTree 21 0 R >>",
        ),
        (21, "<< /Kids [21 0 R 22 0 R 22 0 R] >>"),
        (
            22,
            "<< /Limits [1 9] /Nums [1 11 0 R 2 12 0 R 9 [12 0 R]] >>",
        ),
    ]);
    let mut doc = open(tagged("/StructTreeRoot 10 0 R", &objects));
    assert_eq!(doc.untie_removed_annotations().unwrap(), 1);
    let doc = open(saved(&doc));
    let tree = dict(&doc, root(&doc).get(b"ParentTree"));
    let leaf = dict(&doc, items(&doc, tree.get(b"Kids")).get(1));
    assert_eq!(items(&doc, leaf.get(b"Nums")).len(), 4);
    let limits: Vec<i64> = items(&doc, leaf.get(b"Limits"))
        .iter()
        .filter_map(Object::as_i64)
        .collect();
    assert_eq!(limits, [2, 9], "the limits are the keys left");
}

#[test]
fn a_leaf_of_the_parent_tree_left_empty_goes_from_its_parent() {
    let mut objects = ELEMENTS[..2].to_vec();
    objects.extend([
        (
            10,
            "<< /Type /StructTreeRoot /K [11 0 R 12 0 R] /ParentTree << /Kids [21 0 R 22 0 R] >> >>",
        ),
        (21, "<< /Limits [1 1] /Nums [1 11 0 R] >>"),
        (22, "<< /Limits [2 9] /Nums [2 12 0 R 9 [12 0 R]] >>"),
    ]);
    let mut doc = open(tagged("/StructTreeRoot 10 0 R", &objects));
    assert_eq!(doc.untie_removed_annotations().unwrap(), 1);
    let doc = open(saved(&doc));
    let tree = dict(&doc, root(&doc).get(b"ParentTree"));
    let kids = items(&doc, tree.get(b"Kids"));
    assert_eq!(kids.len(), 1);
    assert_eq!(items(&doc, dict(&doc, kids.first()).get(b"Nums")).len(), 4);
}

#[test]
fn an_element_only_the_parent_tree_or_the_id_tree_leads_to_is_untied_too() {
    // The element 11 was taken out of the root's kids, not out of the parent tree; the element 13
    // is reached from the ID tree alone.
    let objects = [
        (
            10,
            "<< /Type /StructTreeRoot /K [12 0 R] /ParentTree 20 0 R \
             /IDTree << /Names [(orphan) 13 0 R] >> >>",
        ),
        ELEMENTS[0],
        ELEMENTS[1],
        (
            13,
            "<< /Type /StructElem /S /Note /ID (orphan) /Alt (ALT-OF-ORPHAN) \
             /K << /Type /OBJR /Obj 7 0 R >> >>",
        ),
        (
            7,
            "<< /Type /Annot /Subtype /Text /Rect [0 0 10 10] /Contents (ORPHAN-NOTE) >>",
        ),
        ELEMENTS[2],
    ];
    let mut doc = open(tagged("/StructTreeRoot 10 0 R", &objects));
    assert_eq!(doc.untie_removed_annotations().unwrap(), 2);
    let pdf = saved(&doc);
    for gone in [
        "REMOVED-NOTE",
        "ALT-OF-REMOVED",
        "ORPHAN-NOTE",
        "ALT-OF-ORPHAN",
    ] {
        assert!(!contains(&pdf, gone), "{gone} is still in the file");
    }
}

#[test]
fn an_element_two_parents_list_leaves_both() {
    // The elements 30 and 31 both list the element 11, which ties the comment, next to their
    // own text.
    let objects = [
        (10, "<< /Type /StructTreeRoot /K [30 0 R 31 0 R] >>"),
        (
            11,
            "<< /Type /StructElem /S /Annot /K << /Type /OBJR /Obj 4 0 R >> >>",
        ),
        (
            30,
            "<< /Type /StructElem /S /P /P 10 0 R /Pg 3 0 R /K [0 11 0 R] >>",
        ),
        (
            31,
            "<< /Type /StructElem /S /P /P 10 0 R /Pg 3 0 R /K [11 0 R 1] >>",
        ),
    ];
    let mut doc = open(tagged("/StructTreeRoot 10 0 R", &objects));
    assert_eq!(doc.untie_removed_annotations().unwrap(), 1);
    let doc = open(saved(&doc));
    for (index, mcid) in [(0, 0), (1, 1)] {
        let element = dict(&doc, items(&doc, root(&doc).get(b"K")).get(index));
        let kids: Vec<Object> = items(&doc, element.get(b"K"));
        assert_eq!(kids, [Object::Integer(mcid)], "element {index}");
    }
}

#[test]
fn an_element_of_its_own_listed_by_an_element_in_place_is_walked() {
    let objects = [
        (10, "<< /Type /StructTreeRoot /K [11 0 R] >>"),
        (
            11,
            "<< /Type /StructElem /S /Sect /P 10 0 R /Pg 3 0 R /K [0 << /S /Span /K 13 0 R >>] >>",
        ),
        (
            13,
            "<< /Type /StructElem /S /Annot /Alt (ALT-OF-REMOVED) /K << /Type /OBJR /Obj 4 0 R >> >>",
        ),
    ];
    let mut doc = open(tagged("/StructTreeRoot 10 0 R", &objects));
    assert_eq!(doc.untie_removed_annotations().unwrap(), 1);
    let pdf = saved(&doc);
    assert!(!contains(&pdf, "REMOVED-NOTE") && !contains(&pdf, "ALT-OF-REMOVED"));
    let doc = open(pdf);
    let section = dict(&doc, items(&doc, root(&doc).get(b"K")).first());
    assert_eq!(items(&doc, section.get(b"K")), [Object::Integer(0)]);
}

#[test]
fn a_key_of_the_comment_a_page_holds_too_keeps_the_page_entry() {
    // The comment claims the key 9, which is the page's: its value, an array of its own, is the
    // page's content, not the comment's element.
    let objects = [
        (
            4,
            "<< /Type /Annot /Subtype /Text /Rect [0 0 10 10] /Contents (REMOVED-NOTE) /StructParent 9 >>",
        ),
        (
            10,
            "<< /Type /StructTreeRoot /K [11 0 R 12 0 R] /ParentTree << /Nums [9 21 0 R] >> >>",
        ),
        ELEMENTS[0],
        ELEMENTS[1],
        (21, "[12 0 R]"),
    ];
    let mut doc = open(tagged("/StructTreeRoot 10 0 R", &objects));
    assert_eq!(doc.untie_removed_annotations().unwrap(), 1);
    let doc = open(saved(&doc));
    let tree = dict(&doc, root(&doc).get(b"ParentTree"));
    assert_eq!(items(&doc, tree.get(b"Nums")).len(), 2);
}

#[test]
fn a_tree_deeper_than_sealwax_walks_is_refused() {
    // Each array lists an element written in place whose kids are the next array, 40 levels down
    // to the reference to the comment.
    let mut bodies: Vec<(u32, String)> = (0..40)
        .map(|level| {
            (
                100 + level,
                format!("[<< /S /Span /K {} 0 R >>]", 101 + level),
            )
        })
        .collect();
    bodies.push((140, "[<< /Type /OBJR /Obj 4 0 R >>]".to_owned()));
    let mut objects: Vec<(u32, &str)> = bodies.iter().map(|(n, b)| (*n, b.as_str())).collect();
    objects.push((10, "<< /Type /StructTreeRoot /K 100 0 R >>"));
    let mut doc = open(tagged("/StructTreeRoot 10 0 R", &objects));
    assert!(matches!(
        doc.untie_removed_annotations(),
        Err(Error::LimitExceeded { .. })
    ));
}
