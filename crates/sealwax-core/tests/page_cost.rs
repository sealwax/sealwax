//! What drawing a page costs is counted with the resources and the font hayro draws each content
//! with, and with what it reads again at each use.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::pdf;
use sealwax_core::{Document, Error, OpenOptions};

const FORM: &str = "/Type /XObject /Subtype /Form /BBox [0 0 9 9]";

fn stream(dict: &str, data: &str) -> String {
    format!(
        "<< {dict} /Length {} >>\nstream\n{data}\nendstream",
        data.len()
    )
}

/// A page with `contents` and `entries`, object 5 and on being `more`.
fn open(contents: &str, entries: &str, more: &[String]) -> Document {
    let page = format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] /Contents {contents} {entries} >>"
    );
    let mut objects = vec![
        (1, "<< /Type /Catalog /Pages 2 0 R >>"),
        (2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        (3, page.as_str()),
    ];
    objects.extend((5..).zip(more.iter().map(String::as_str)));
    Document::open(pdf(&objects, false), &OpenOptions::default()).unwrap()
}

/// What drawing `content`, object 4 and on being it and `more`, costs.
fn cost(content: &str, resources: &str, more: &[String]) -> u64 {
    let mut objects = more.to_vec();
    objects.push(stream("", content));
    let contents = format!("{} 0 R", 4 + objects.len());
    let resources = format!("/Resources << {resources} >>");
    open(&contents, &resources, &objects)
        .check_pages()
        .unwrap()
        .page_cost
}

/// An appearance without resources has those of its page.
#[test]
fn an_appearance_draws_with_the_resources_of_its_page() {
    let entries = "/Resources << /XObject << /X 6 0 R >> >> \
                   /Annots [<< /Type /Annot /Subtype /Stamp /Rect [0 0 9 9] /AP << /N 5 0 R >> >>]";
    let more = [
        stream(FORM, "/X Do"),
        stream(FORM, &"0 0 m ".repeat(100)),
        stream("", ""),
    ];
    let peaks = open("7 0 R", entries, &more).check_pages().unwrap();
    // The annotation, what it draws, and what that one draws, with the 600 bytes read.
    assert_eq!(peaks.page_cost, 1 + 1 + 100 + 2 * (600 / 64));
}

/// A form starts with the font of what draws it, and a font comes back with the state.
#[test]
fn glyphs_count_whatever_sets_their_font() {
    let type3 = "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1 1] /FontMatrix [1 0 0 1 0 0] \
                 /CharProcs << /a 6 0 R >> /Encoding << /Differences [97 /a] >> /FirstChar 97 \
                 /LastChar 97 /Widths [1] >>";
    let more = [
        type3.to_owned(),
        // Drawn with the resources of what shows it: 2 operators there, 1 on the page.
        stream("", "1 0 d0 /Shape Do"),
        stream(FORM, "(aa) Tj"),
        stream(
            &format!("{FORM} /Resources << /XObject << /Shape 9 0 R >> >>"),
            "(aa) Tj",
        ),
        stream(FORM, "n"),
    ];
    let resources = "/Font << /T 5 0 R /P << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> \
                     /ExtGState << /G << /Font [5 0 R 1] >> /N << /LW 1 >> >> \
                     /XObject << /Shows 7 0 R /Own 8 0 R >>";
    let glyphs = |glyph: u64| 2 * (1 + glyph);
    for (content, expected) in [
        ("/T 1 Tf (aa) Tj", 2 + glyphs(2)),
        ("/G gs /N gs (aa) Tj", 3 + glyphs(2)),
        ("/T 1 Tf /Shows Do", 2 + 1 + glyphs(2)),
        ("/T 1 Tf /Own Do", 2 + 1 + glyphs(3)),
        ("/T 1 Tf q /P 1 Tf Q (aa) Tj", 5 + glyphs(2)),
        ("q /T 1 Tf Q (aa) Tj", 4 + glyphs(0)),
        (
            "/T 1 Tf /P 1 Tf (aa) Tj /Shows Do",
            4 + glyphs(0) + 1 + glyphs(0),
        ),
        ("/Shows Do /T 1 Tf /Shows Do", 3 + 2 + glyphs(0) + glyphs(2)),
    ] {
        assert_eq!(cost(content, resources, &more), expected, "{content}");
    }
}

/// hayro reads what a name leads to at each use, however long it is.
#[test]
fn what_is_read_again_counts_each_time() {
    for length in [40_000, 100_000] {
        let pad = format!("/Pad ({})", "x".repeat(length));
        let more = [
            format!("<< /LW 1 {pad} >>"),
            format!("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica {pad} >>"),
            format!(
                "[/Separation /Spot /DeviceGray << /FunctionType 2 /Domain [0 1] /N 1 {pad} >>]"
            ),
            format!("<< /ShadingType 2 /ColorSpace /DeviceGray /Coords [0 0 1 1] {pad} >>"),
            format!("<< /PatternType 2 /Shading << /ShadingType 2 {pad} >> >>"),
            stream(&format!("{FORM} {pad}"), ""),
        ];
        let resources = "/ExtGState << /N 5 0 R >> /Font << /N 6 0 R >> /ColorSpace << /N 7 0 R >> \
                         /Shading << /N 8 0 R >> /Pattern << /N 9 0 R >> /XObject << /N 10 0 R >>";
        let each = u64::try_from(length).unwrap() / 64;
        for operator in ["/N gs", "/N 1 Tf", "/N cs", "/N sh", "/N scn", "/N Do"] {
            let used = cost(&format!("{operator} ").repeat(100), resources, &more);
            assert!(
                (95 * each..110 * each).contains(&used),
                "{operator}: {used}"
            );
        }
    }
}

/// Meshes and the functions of a state or a shading are decoded at each use.
#[test]
fn what_is_decoded_again_counts_each_time() {
    let data = "0".repeat(64_000);
    let more = [
        stream(
            "/ShadingType 4 /ColorSpace /DeviceGray /BitsPerCoordinate 8",
            &data,
        ),
        stream("/FunctionType 4 /Domain [0 1] /Range [0 1]", &data),
        // hayro keeps four bytes for each of its bits.
        stream(
            "/FunctionType 0 /Domain [0 1] /Range [0 1] /BitsPerSample 1",
            &data[..2_000],
        ),
    ];
    let resources = "/Shading << /Mesh 5 0 R /Axial << /ShadingType 2 /ColorSpace /DeviceGray \
                     /Function 6 0 R >> >> /ExtGState << /State << /TR 6 0 R >> /Bits << /TR 7 0 R >> \
                     /Mask << /SMask << /S /Alpha /TR 6 0 R >> >> >>";
    for operator in ["/Mesh sh", "/Axial sh", "/State gs", "/Bits gs", "/Mask gs"] {
        let used = cost(&format!("{operator} ").repeat(100), resources, &more);
        assert!((100_000..130_000).contains(&used), "{operator}: {used}");
    }
}

#[test]
fn long_annotations_and_parts_of_a_content_count() {
    let pad = "x".repeat(64_000);
    let annotation = format!("<< /Type /Annot /Subtype /Link /Rect [0 0 9 9] /Pad ({pad}) >>");
    let more = [annotation, stream(&format!("/Pad ({pad})"), "q Q")];
    let cost = |contents: &str, annotations: &str| {
        let entries = format!("/Annots [{annotations}]");
        let checked = open(contents, &entries, &more).check_pages();
        checked.unwrap().page_cost
    };
    let used = cost("[]", &"5 0 R ".repeat(100));
    assert!((99_000..110_000).contains(&used), "{used}");
    // The parts count together, up to what one stream may hold.
    let contents = format!("[{}]", "6 0 R ".repeat(5_000));
    match open(&contents, "", &more).check_pages() {
        Err(Error::LimitExceeded { what }) => assert_eq!(what, "max_stream_bytes"),
        other => panic!("{other:?}"),
    }
    assert!(cost(&format!("[{}]", "6 0 R ".repeat(50)), "") < 200_000);
}

/// Past 65,536 saved states, hayro no longer restores the font.
#[test]
fn states_saved_one_in_another_are_bounded() {
    assert_eq!(
        cost(&"q Q ".repeat(70_000), "", &[]),
        140_000 + 280_000 / 64
    );
    let more = [stream("", &"q ".repeat(70_000))];
    match open("5 0 R", "", &more).check_pages() {
        Err(Error::LimitExceeded { what }) => assert_eq!(what, "saved states"),
        other => panic!("{other:?}"),
    }
}
