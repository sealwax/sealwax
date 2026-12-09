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
    let copy = open(document()).rebuilt_for_redaction().unwrap();
    let saved = open(copy.save(&SaveOptions::default()).unwrap());
    let shared = page(300.0, 400.0, &["Shared"]);
    let first = page(100.0, 200.0, &["Own"]);
    assert_eq!(pages(&saved), [first, shared.clone(), shared]);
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
