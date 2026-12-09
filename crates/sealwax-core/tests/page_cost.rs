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

/// A Type 3 font whose only glyph, `a`, object `glyph` draws.
fn type3(glyph: u32) -> String {
    format!(
        "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1 1] /FontMatrix [1 0 0 1 0 0] \
         /CharProcs << /a {glyph} 0 R >> /Encoding << /Differences [97 /a] >> /FirstChar 97 \
         /LastChar 97 /Widths [1] >>"
    )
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
    let more = [
        type3(6),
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
                     /ExtGState << /G << /Font [5 0 R 1] >> /N << /LW 1 >> \
                     /Bare << /Font [<< /Type /Font /Subtype /Type1 >>] >> >> \
                     /XObject << /Shows 7 0 R /Own 8 0 R >>";
    let glyphs = |glyph: u64| 2 * (1 + glyph);
    for (content, expected) in [
        ("/T 1 Tf (aa) Tj", 2 + glyphs(2)),
        ("/G gs /N gs (aa) Tj", 3 + glyphs(2)),
        ("/T 1 Tf /Shows Do", 2 + 1 + glyphs(2)),
        // Without a size, or a name, hayro keeps the font it has.
        ("/T 1 Tf /Bare gs (aa) Tj", 3 + glyphs(2)),
        ("/T 1 Tf /P /P Tf (aa) Tj", 3 + glyphs(2)),
        ("/T 1 Tf Tf (aa) Tj", 3 + glyphs(2)),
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
        for operator in ["/N gs", "/N 1 Tf", "/N cs", "/N sh", "/N scn", "/N Do"] {
            let used = cost(&format!("{operator} ").repeat(100), resources, &more);
            // A font is only compared with those hayro keeps, but one too long to keep.
            let bytes = if operator == "/N 1 Tf" && length < 65_536 {
                1024
            } else {
                64
            };
            let each = u64::try_from(length).unwrap() / bytes;
            assert!(
                (95 * each..110 * each).contains(&used),
                "{operator}: {used}"
            );
        }
    }
}

/// The triangles of a mesh are drawn and the functions of a state made at each use. hayro keeps
/// what it makes of the functions and colours of a shading: gradients in a large profile were
/// refused.
#[test]
fn what_is_made_again_counts_each_time() {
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
        stream("/N 4", &data),
    ];
    let resources = "/Shading << /Mesh 5 0 R /Axial << /ShadingType 2 /ColorSpace [/ICCBased 8 0 R] \
                     /Function 6 0 R >> >> /Pattern << /P << /PatternType 2 /Shading << \
                     /ShadingType 2 /ColorSpace [/ICCBased 8 0 R] >> >> >> \
                     /ExtGState << /State << /TR 6 0 R >> /Bits << /TR 7 0 R >> \
                     /Mask << /SMask << /S /Alpha /TR 6 0 R >> >> >>";
    for (operator, expected) in [
        ("/Mesh sh", 100_000..130_000),
        ("/State gs", 100_000..130_000),
        ("/Bits gs", 100_000..130_000),
        ("/Mask gs", 100_000..130_000),
        ("/Axial sh", 100..400),
        ("/P scn", 100..400),
    ] {
        let used = cost(&format!("{operator} ").repeat(100), resources, &more);
        assert!(expected.contains(&used), "{operator}: {used}");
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

/// hayro keeps 65,536 saved states, those of the page and its forms together: past them, it no
/// longer restores the font. That matters for one whose glyphs are contents.
#[test]
fn states_saved_one_in_another_are_bounded_with_glyphs() {
    let checked = |content: &str| {
        let more = [
            type3(6),
            stream("", "1 0 d0"),
            stream(FORM, &"q ".repeat(7_000)),
            stream(FORM, &"q Q ".repeat(7_000)),
            stream("", content),
        ];
        let resources =
            "/Resources << /Font << /T 5 0 R >> /XObject << /Deep 7 0 R /Flat 8 0 R >> >>";
        match open("9 0 R", resources, &more).check_pages() {
            Ok(_) => None,
            Err(Error::LimitExceeded { what }) => Some(what),
            Err(error) => panic!("{error}"),
        }
    };
    let saves = "q ".repeat(59_000);
    assert_eq!(checked(&"q ".repeat(70_000)), None);
    assert_eq!(checked(&format!("{saves} /Deep Do")), None);
    assert_eq!(checked(&format!("{saves} /Flat Do /T 1 Tf")), None);
    assert_eq!(checked(&"q /T 1 Tf Q ".repeat(70_000)), None);
    let refused = Some("saved states");
    assert_eq!(checked(&format!("{saves} /Deep Do /T 1 Tf")), refused);
    assert_eq!(
        checked(&format!("/T 1 Tf {}", "q ".repeat(70_000))),
        refused
    );
}

/// Resources and appearances are read each time what has them is drawn.
#[test]
fn long_resources_and_appearances_count() {
    let more = [
        stream(&format!("{FORM} /Resources 6 0 R"), ""),
        format!("<< /Pad ({}) >>", "x".repeat(256_000)),
    ];
    let used = cost(&"/X Do ".repeat(100), "/XObject << /X 5 0 R >>", &more);
    assert!((99_000..110_000).contains(&used), "{used}");

    let states: String = (0..5_000)
        .map(|state| format!("/S{state} 5 0 R "))
        .collect();
    let more = [
        stream(FORM, ""),
        format!("<< /N << {states} >> >>"),
        "<< /Type /Annot /Subtype /Widget /Rect [0 0 9 9] /AP 6 0 R >>".to_owned(),
    ];
    let entries = format!("/Annots [{}]", "7 0 R ".repeat(1_000));
    let checked = open("[]", &entries, &more).check_pages().unwrap();
    assert!(checked.page_cost > 900_000, "{}", checked.page_cost);
}

/// A form that shows no text is walked once, whatever the font around it: 22 s went in walking one
/// again for each.
#[test]
fn a_form_without_text_is_walked_once_for_all_fonts() {
    let taken = |uses: u32| {
        let mut more = vec![stream("", "1 0 d0"), stream(FORM, &"n ".repeat(400_000))];
        let (mut fonts, mut content) = (String::new(), String::new());
        for font in 0..uses {
            fonts += &format!("/F{font} {} 0 R ", 5 + more.len());
            content += &format!("/F{font} 1 Tf /X Do ");
            more.push(type3(5));
        }
        let resources = format!("/XObject << /X 6 0 R >> /Font << {fonts} >>");
        let start = std::time::Instant::now();
        assert!(cost(&content, &resources, &more) > u64::from(uses) * 400_000);
        start.elapsed()
    };
    let once = taken(1);
    let all = taken(45);
    assert!(all < once * 15, "{once:?}, then {all:?}");
}

/// hayro makes the colour space of an image again each time it draws it, and reads again its layers,
/// the group of a form, and those of the document where it starts anew.
#[test]
fn what_is_read_beside_what_is_drawn_counts_each_time() {
    let image = |entries: &str| {
        let dict = format!(
            "/Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 {entries}"
        );
        stream(&dict, "a")
    };
    let long = format!("({})", "a".repeat(64_000));
    let list = format!("[{}]", "9 0 R ".repeat(10_000));
    let group = format!("<< /S /Transparency /Long {long} >>");
    for (case, drawn, object) in [
        (
            "palette",
            image("/ColorSpace [/Indexed /DeviceRGB 1 6 0 R]"),
            &long,
        ),
        (
            "colour space",
            image("/ColorSpace 6 0 R"),
            &format!("[/Indexed /DeviceRGB 1 {long}]"),
        ),
        (
            "layers of an image",
            image("/ColorSpace /DeviceGray /OC << /OCGs 6 0 R >>"),
            &list,
        ),
        (
            "layers of a form",
            stream(&format!("{FORM} /OC << /OCGs 6 0 R >>"), "n"),
            &list,
        ),
        (
            "group of a form",
            stream(&format!("{FORM} /Group 6 0 R"), "n"),
            &group,
        ),
    ] {
        let resources = "/XObject << /X 5 0 R >>";
        let cost = |times| {
            cost(
                &"/X Do ".repeat(times),
                resources,
                &[drawn.clone(), object.clone()],
            )
        };
        let each = (cost(20) - cost(10)) / 10;
        // A palette written in its colour space is read, then copied.
        assert!((900..2100).contains(&each), "{case}: {each}");
    }
    let resources = "/Properties << /L << /Type /OCMD /OCGs 5 0 R >> >>";
    let cost = |times| {
        cost(
            &"/OC /L BDC EMC ".repeat(times),
            resources,
            std::slice::from_ref(&list),
        )
    };
    let each = (cost(20) - cost(10)) / 10;
    assert!((900..1200).contains(&each), "layers of a content: {each}");
}

#[test]
fn the_layers_of_the_document_count_where_hayro_starts_anew() {
    let list = format!("[{}]", "9 0 R ".repeat(10_000));
    let pattern = stream(
        "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 9 9] /XStep 9 /YStep 9 \
         /Resources << >>",
        "n",
    );
    let mask = "<< /SMask << /S /Alpha /G 6 0 R >> >>";
    let (glyph, form) = (stream("", "1 0 d0"), stream(FORM, "n"));
    let font = type3(8);
    let cost = |content: &str, annotations: usize| {
        let catalog = "<< /Type /Catalog /Pages 2 0 R /OCProperties << /D << /OFF 10 0 R >> >> >>";
        let annotation = "<< /Type /Annot /Subtype /Square /Rect [0 0 9 9] >> ".repeat(annotations);
        let page = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] /Contents 4 0 R /Annots [{annotation}] \
             /Resources << /Pattern << /P 5 0 R >> /ExtGState << /G {mask} >> /Font << /T 7 0 R >> \
             >> >>"
        );
        let content = stream("", content);
        let objects = [
            (1, catalog),
            (2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
            (3, page.as_str()),
            (4, content.as_str()),
            (5, pattern.as_str()),
            (6, form.as_str()),
            (7, font.as_str()),
            (8, glyph.as_str()),
            (10, list.as_str()),
        ];
        let doc = Document::open(pdf(&objects, false), &OpenOptions::default()).unwrap();
        doc.check_pages().unwrap().page_cost
    };
    for (case, content) in [
        ("pattern", "/P scn "),
        ("soft mask", "/G gs "),
        ("glyph", "/T 1 Tf (a) Tj "),
    ] {
        let each = (cost(&content.repeat(20), 0) - cost(&content.repeat(10), 0)) / 10;
        assert!((900..1200).contains(&each), "{case}: {each}");
    }
    let each = (cost("", 20) - cost("", 10)) / 10;
    assert!((900..1200).contains(&each), "annotation: {each}");
}

/// A font too long to be kept is read again at each `Tf`, which can take seconds for a few of them.
#[test]
fn a_long_font_counts_each_time_it_is_set() {
    let long = "x".repeat(200_000);
    let fonts = |filler: &str| {
        let font = format!("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /X ({filler}) >>");
        cost(&"/A 1 Tf ".repeat(50), "/Font << /A 5 0 R >>", &[font])
    };
    let (short, long) = (fonts("x"), fonts(&long));
    assert!(long > 45 * 200_000 / 64, "{long}");
    assert!(short < 1_000, "{short}");
}
