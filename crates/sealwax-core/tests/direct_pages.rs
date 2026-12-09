//! Pages written in the page tree, which should be objects of their own: they are read, and so are
//! saved, copied and changed as the others.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use sealwax_core::{Document, Error, Object, OpenOptions, Rect, SaveOptions, XrefFormat};

/// Two pages written in their tree, then one of its own.
fn document() -> Vec<u8> {
    let first = "<< /Type /Page /Contents 4 0 R /MediaBox [0 0 100 200] \
                 /Resources << /Font << /Own 6 0 R /Unused 7 0 R >> >> >>";
    // It names no parent, and inherits from the node it is in.
    let second = "<< /Type /Page /Contents 5 0 R >>";
    let tree = format!(
        "<< /Type /Pages /Count 3 /MediaBox [0 0 300 400] \
         /Resources << /Font << /Shared 6 0 R >> >> /Kids [{first} {second} 3 0 R] >>"
    );
    let content = |font: &str| {
        let data = format!("BT /{font} 9 Tf (a) Tj ET");
        format!("<< /Length {} >>\nstream\n{data}\nendstream", data.len())
    };
    let (own, shared) = (content("Own"), content("Shared"));
    common::pdf(
        &[
            (1, "<< /Type /Catalog /Pages 2 0 R >>"),
            (2, &tree),
            (
                3,
                "<< /Type /Page /Parent 2 0 R /Contents 5 0 R /Rotate 90 >>",
            ),
            (4, &own),
            (5, &shared),
            (6, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"),
            (7, "<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>"),
        ],
        false,
    )
}

fn open(data: Vec<u8>) -> Document {
    Document::open(data, &OpenOptions::default()).unwrap()
}

/// The size of each page, and the fonts its resources name.
fn pages(doc: &Document) -> Vec<(f64, f64, Vec<String>)> {
    let fonts = |id| -> Vec<String> {
        let page = doc.object(id).unwrap().unwrap();
        let resolved = |object: Option<&Object>| match object {
            Some(Object::Ref(id)) => doc.object(*id).unwrap(),
            other => other.cloned(),
        };
        let resources = resolved(page.as_dict().unwrap().get(b"Resources")).unwrap();
        let fonts = resolved(resources.as_dict().unwrap().get(b"Font")).unwrap();
        let names = fonts.as_dict().unwrap().iter();
        names
            .map(|(name, _)| String::from_utf8(name.0.clone()).unwrap())
            .collect()
    };
    let ids = doc.page_ids();
    let sizes = doc.geometry();
    sizes
        .iter()
        .zip(ids)
        .map(|(page, id)| {
            let shown = page.crop_box;
            (shown.width(), shown.height(), fonts(id.unwrap()))
        })
        .collect()
}

fn page(width: f64, height: f64, fonts: &[&str]) -> (f64, f64, Vec<String>) {
    let fonts = fonts.iter().map(|name| (*name).to_owned()).collect();
    (width, height, fonts)
}

#[test]
fn pages_written_in_their_tree_are_saved() {
    let doc = open(document());
    let ids = doc.page_ids();
    assert!(ids[0] != ids[1] && ids[1] != ids[2], "{ids:?}");
    for xref in [XrefFormat::Table, XrefFormat::Stream] {
        let saved = open(doc.save(&SaveOptions::default().xref(xref)).unwrap());
        let shared = page(300.0, 400.0, &["Shared"]);
        let first = page(100.0, 200.0, &["Own", "Unused"]);
        assert_eq!(pages(&saved), [first, shared.clone(), shared]);
    }
}

#[test]
fn pages_written_in_their_tree_keep_what_they_name_in_a_redacted_copy() {
    let mut doc = open(document());
    let shared = page(300.0, 400.0, &["Shared"]);
    let first = page(100.0, 200.0, &["Own"]);
    let expected = [first, shared.clone(), shared];
    let copy = doc.rebuilt_for_redaction().unwrap();
    let saved = open(copy.save(&SaveOptions::default()).unwrap());
    assert_eq!(pages(&saved), expected);
    // Once changed, the document is read again, and its pages share an object it did not have.
    let whole = Rect::from_corners(0.0, 0.0, 100.0, 200.0);
    doc.set_crop_box(0, whole).unwrap();
    let copy = doc.rebuilt_for_redaction().unwrap();
    let saved = open(copy.save(&SaveOptions::default()).unwrap());
    assert_eq!(pages(&saved), expected);
}

#[test]
fn a_page_written_in_its_tree_is_changed_alone() {
    let mut doc = open(document());
    let crop = Rect::from_corners(10.0, 10.0, 60.0, 90.0);
    doc.set_crop_box(1, crop).unwrap();
    // An update would leave the page as it is in its tree.
    let update = doc.save_incremental();
    assert!(
        matches!(update, Err(Error::Unsupported { .. })),
        "{update:?}"
    );
    let saved = open(doc.save(&SaveOptions::default()).unwrap());
    let sizes: Vec<_> = pages(&saved)
        .into_iter()
        .map(|page| (page.0, page.1))
        .collect();
    assert_eq!(sizes, [(100.0, 200.0), (50.0, 80.0), (300.0, 400.0)]);
}

/// Many pages in one node take no longer each than a few.
#[test]
fn many_pages_written_in_one_node_are_saved() {
    let kids = "<< /Type /Page /Contents 3 0 R >> ".repeat(20_000);
    let tree = format!("<< /Type /Pages /Count 20000 /MediaBox [0 0 9 9] /Kids [{kids}] >>");
    let objects = [
        (1, "<< /Type /Catalog /Pages 2 0 R >>"),
        (2, tree.as_str()),
        (3, "<< /Length 1 >>\nstream\nn\nendstream"),
    ];
    let start = std::time::Instant::now();
    let doc = open(common::pdf(&objects, false));
    let saved = open(doc.save(&SaveOptions::default()).unwrap());
    assert_eq!(saved.page_count(), 20_000);
    assert!(
        start.elapsed() < std::time::Duration::from_secs(30),
        "{:?}",
        start.elapsed()
    );
}

/// Right after the bracket of an array that is an object of its own.
#[test]
fn a_page_that_starts_the_array_it_is_in_is_not_taken_for_it() {
    for kids in ["[<<", "[ <<"] {
        let kids = format!("{kids} /Type /Page /Contents 4 0 R >>]");
        let mut doc = open(common::pdf(
            &[
                (1, "<< /Type /Catalog /Pages 2 0 R >>"),
                (
                    2,
                    "<< /Type /Pages /Count 1 /MediaBox [0 0 300 400] /Kids 3 0 R \
                     /Resources << /Font << /F 5 0 R >> >> >>",
                ),
                (3, &kids),
                (4, "<< /Length 1 >>\nstream\nn\nendstream"),
                (5, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"),
            ],
            false,
        ));
        doc.set_crop_box(0, Rect::from_corners(0.0, 0.0, 50.0, 80.0))
            .unwrap();
        let update = doc.save_incremental();
        assert!(matches!(update, Err(Error::Unsupported { .. })), "{kids}");
        let saved = open(doc.save(&SaveOptions::default()).unwrap());
        assert_eq!(pages(&saved), [page(50.0, 80.0, &["F"])], "{kids}");
    }
}

/// What a page or a node inherits comes from the node that names it in its `/Kids`, whatever
/// parent it names: none, one outside the tree, or an object that is no node.
#[test]
fn a_page_inherits_from_the_node_that_names_it_whatever_parent_it_names() {
    for (node, leaf) in [
        ("/Parent 2 0 R", "/Parent 3 0 R"),
        ("/Parent 2 0 R", ""),
        ("", "/Parent 3 0 R"),
        ("", ""),
        ("/Parent 9 0 R", "/Parent 9 0 R"),
        ("/Parent 2 0 R", "/Parent 7 0 R"),
        ("/Parent 7 0 R", "/Parent 3 0 R"),
        ("/Parent 2 0 R", "/Parent 6 0 R"),
    ] {
        let node = format!("<< /Type /Pages /Count 1 /Kids [4 0 R] {node} >>");
        let leaf = format!("<< /Type /Page /Contents 5 0 R {leaf} >>");
        let doc = open(common::pdf(
            &[
                (1, "<< /Type /Catalog /Pages 2 0 R >>"),
                (
                    2,
                    "<< /Type /Pages /Count 1 /MediaBox [0 0 300 400] /Kids [3 0 R] \
                     /Resources << /Font << /F 6 0 R >> >> >>",
                ),
                (3, &node),
                (4, &leaf),
                (5, "<< /Length 7 >>\nstream\n/F 9 Tf\nendstream"),
                (6, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"),
                (
                    7,
                    "<< /Type /Pages /Count 1 /MediaBox [0 0 500 200] /Kids [4 0 R] \
                     /Resources << >> >>",
                ),
            ],
            false,
        ));
        let expected = [page(300.0, 400.0, &["F"])];
        let copy = doc.rebuilt_for_redaction().unwrap();
        for doc in [&doc, &copy] {
            let saved = open(doc.save(&SaveOptions::default()).unwrap());
            assert_eq!(pages(&saved), expected, "{node} {leaf}");
        }
    }
}

/// Resources written in a node are written once, and not in each of its pages.
#[test]
fn pages_share_the_resources_they_inherit() {
    let mut names = String::new();
    for name in 0..500 {
        names += &format!("/F{name} 4 0 R ");
    }
    let kids = "<< /Type /Page /Contents 3 0 R >> ".repeat(500);
    let tree = format!(
        "<< /Type /Pages /Count 500 /MediaBox [0 0 9 9] /Resources << /Font << {names} >> >> \
         /Kids [{kids}] >>"
    );
    let content = "<< /Length 10 >>\nstream\n/F499 9 Tf\nendstream";
    let objects = [
        (1, "<< /Type /Catalog /Pages 2 0 R >>"),
        (2, tree.as_str()),
        (3, content),
        (4, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"),
    ];
    let doc = open(common::pdf(&objects, false));
    let copy = doc.rebuilt_for_redaction().unwrap();
    for (doc, fonts) in [(&doc, 500), (&copy, 1)] {
        let saved = doc
            .save(&SaveOptions::default().xref(XrefFormat::Table))
            .unwrap();
        assert!(saved.len() < 200_000, "{}", saved.len());
        let pages = pages(&open(saved));
        assert_eq!(pages.len(), 500);
        assert!(
            pages
                .iter()
                .all(|page| page.2.len() == fonts && page.2.contains(&"F499".to_owned()))
        );
    }
}

/// A node written in the `/Kids` of another, which no `/Parent` can name, hands down what it has.
#[test]
fn a_node_written_in_its_tree_hands_down_what_it_has() {
    for leaf in ["", "/Parent 2 0 R"] {
        let tree = "<< /Type /Pages /Count 1 /MediaBox [0 0 300 400] /Kids [<< /Type /Pages \
                    /Count 1 /MediaBox [0 0 100 200] /Resources << /Font << /F 6 0 R >> >> \
                    /Kids [4 0 R] >>] >>";
        let leaf = format!("<< /Type /Page /Contents 5 0 R {leaf} >>");
        let doc = open(common::pdf(
            &[
                (1, "<< /Type /Catalog /Pages 2 0 R >>"),
                (2, tree),
                (4, &leaf),
                (5, "<< /Length 7 >>\nstream\n/F 9 Tf\nendstream"),
                (6, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"),
            ],
            false,
        ));
        let expected = [page(100.0, 200.0, &["F"])];
        let copy = doc.rebuilt_for_redaction().unwrap();
        for doc in [&doc, &copy] {
            let saved = open(doc.save(&SaveOptions::default()).unwrap());
            assert_eq!(pages(&saved), expected, "{leaf}");
        }
    }
}
