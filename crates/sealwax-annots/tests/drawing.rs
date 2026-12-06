//! Text, lines and rectangles drawn on a page, and links: written as asked, on the page as it
//! shows, and refused whole when a value cannot be taken.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use sealwax_annots::{Shape, TextAnchor, add_link, draw_shapes};
use sealwax_core::{Dict, Document, Object, OpenOptions, SaveOptions};

/// A document of one page of 600 by 800 points, opened again so that it is the input's.
fn page() -> Document {
    let mut doc = Document::empty().unwrap();
    doc.add_page(600.0, 800.0).unwrap();
    let saved = doc.save(&SaveOptions::default()).unwrap();
    Document::open(saved, &OpenOptions::default()).unwrap()
}

fn text(text: &str, font: &str) -> Shape {
    Shape::Text {
        at: [80.0, 100.0],
        text: text.to_owned(),
        font: font.to_owned(),
        size: 12.0,
        color: [0.0, 0.0, 0.0],
        angle: 0.0,
        opacity: 1.0,
        anchor: TextAnchor::Start,
    }
}

fn page_dict(doc: &Document) -> Dict {
    let id = doc.page_ids()[0].unwrap();
    match doc.object(id).unwrap() {
        Some(Object::Dict(page)) => page,
        other => panic!("no page: {other:?}"),
    }
}

/// The streams of the forms the page draws.
fn forms(doc: &Document) -> Vec<Vec<u8>> {
    let resources = page_dict(doc).get(b"Resources").cloned().unwrap();
    let Object::Dict(resources) = resources else {
        panic!("resources");
    };
    let Some(Object::Dict(xobjects)) = resources.get(b"XObject").cloned() else {
        return Vec::new();
    };
    xobjects
        .iter()
        .filter_map(|(_, value)| match value {
            Object::Ref(id) => match doc.object(*id).unwrap() {
                Some(Object::Stream(stream)) => Some(stream.data),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn text_is_written_in_win_ansi_and_what_it_lacks_is_counted() {
    let mut doc = page();
    let replaced = draw_shapes(&mut doc, 0, &[text("Naïveté ✓\nnext", "hebo")]).unwrap();
    assert_eq!(replaced, 1);
    let forms = forms(&doc);
    assert_eq!(forms.len(), 1);
    let drawn = &forms[0];
    assert!(
        drawn.windows(11).any(|w| w == b"(Na\xEFvet\xE9 ?)"),
        "{}",
        String::from_utf8_lossy(drawn)
    );
    // The next line a font's height (1.377 em for Helvetica-Bold) below.
    assert!(String::from_utf8_lossy(drawn).contains("1 0 0 -1 80 116.524 Tm (next) Tj"));
}

#[test]
fn what_cannot_be_drawn_is_refused_and_nothing_is_drawn() {
    let mut doc = page();
    let line = |width: f64, color: [f64; 3]| Shape::Line {
        from: [0.0, 0.0],
        to: [10.0, 10.0],
        width,
        color,
    };
    for shapes in [
        vec![line(1.0, [0.0; 3]), text("x", "Symbol")],
        vec![Shape::Text {
            at: [0.0, 0.0],
            text: "x".to_owned(),
            font: "Helvetica".to_owned(),
            size: 0.0,
            color: [0.0; 3],
            angle: 0.0,
            opacity: 1.0,
            anchor: TextAnchor::Start,
        }],
        vec![line(-1.0, [0.0; 3])],
        vec![line(1.0, [0.0, 2.0, 0.0])],
        vec![Shape::Rectangle {
            rect: [0.0, 0.0, 10.0, 10.0],
            width: 1.0,
            color: None,
            fill: None,
        }],
    ] {
        assert!(draw_shapes(&mut doc, 0, &shapes).is_err(), "{shapes:?}");
    }
    assert!(draw_shapes(&mut doc, 1, &[line(1.0, [0.0; 3])]).is_err());
    assert!(
        add_link(
            &mut doc,
            0,
            [10.0, 10.0, 10.0, 20.0],
            "https://example.org/"
        )
        .is_err()
    );
    assert!(add_link(&mut doc, 0, [10.0, 10.0, 20.0, 20.0], "").is_err());
    assert!(!doc.is_modified());
}

/// A text of `size` points at (300, 400), laid as given.
fn laid(text: &str, font: &str, size: f64, angle: f64, opacity: f64, anchor: TextAnchor) -> Shape {
    Shape::Text {
        at: [300.0, 400.0],
        text: text.to_owned(),
        font: font.to_owned(),
        size,
        color: [0.33, 0.21, 0.54],
        angle,
        opacity,
        anchor,
    }
}

/// What the one form of the page draws, as text.
fn drawn(doc: &Document) -> String {
    let forms = forms(doc);
    assert_eq!(forms.len(), 1);
    String::from_utf8_lossy(&forms[0]).into_owned()
}

#[test]
fn a_text_is_turned_around_its_point_centred_on_it_and_painted_through() {
    let mut doc = page();
    // 100.032 points wide in Helvetica-Bold at 24: half of it lies before the point, along a
    // line that rises at 45 degrees on a page whose y goes down.
    let mark = laid(
        "Filigrane",
        "Helvetica-Bold",
        24.0,
        45.0,
        0.35,
        TextAnchor::Center,
    );
    assert_eq!(draw_shapes(&mut doc, 0, &[mark]).unwrap(), 0);
    let content = drawn(&doc);
    assert!(
        content.starts_with("q /GS0 gs 0.33 0.21 0.54 rg BT /F0 24 Tf"),
        "{content}"
    );
    assert!(
        content.contains("\n0.7071 -0.7071 -0.7071 -0.7071 264.6333 435.3667 Tm (Filigrane) Tj"),
        "{content}"
    );
    // The form names the graphics state its content sets.
    let options = SaveOptions::default().xref(sealwax_core::XrefFormat::Table);
    let saved = doc.save(&options).unwrap();
    let saved = String::from_utf8_lossy(&saved);
    for written in ["/ExtGState", "/GS0", "/CA 0.35", "/ca 0.35"] {
        assert!(saved.contains(written), "{written} in {saved}");
    }
}

#[test]
fn each_line_is_anchored_and_follows_the_turn() {
    // Courier advances by 0.6 em: "abc" at 10 points is 18 points wide, and ends at the point.
    let mut doc = page();
    let ended = laid("abc", "Courier", 10.0, 0.0, 1.0, TextAnchor::End);
    draw_shapes(&mut doc, 0, &[ended]).unwrap();
    let content = drawn(&doc);
    assert!(
        content.starts_with("q 0.33 0.21 0.54 rg BT"),
        "opaque: no graphics state: {content}"
    );
    assert!(
        content.contains("\n1 0 0 -1 282 400 Tm (abc) Tj"),
        "{content}"
    );
    // Written up the page, the second line is to the right of the first, a line's height away.
    let mut doc = page();
    let upward = laid("un\ndeux", "Helvetica", 12.0, 90.0, 1.0, TextAnchor::Start);
    draw_shapes(&mut doc, 0, &[upward]).unwrap();
    let content = drawn(&doc);
    assert!(
        content.contains("\n0 -1 -1 0 300 400 Tm (un) Tj"),
        "{content}"
    );
    assert!(
        content.contains("\n0 -1 -1 0 316.488 400 Tm (deux) Tj"),
        "{content}"
    );
}

#[test]
fn a_line_ends_at_its_point_in_every_face_whose_widths_are_held() {
    // An accent, a middle dot and a mark the encoding lacks, drawn as a question mark: 13.9
    // points wide in Helvetica at 10 points, 14.45 in bold, 18 in Courier whatever its face.
    let faces = [
        ("Helvetica", "286.1"),
        ("Helvetica-Oblique", "286.1"),
        ("Helvetica-Bold", "285.55"),
        ("Helvetica-BoldOblique", "285.55"),
        ("Courier", "282"),
        ("Courier-Bold", "282"),
        ("Courier-Oblique", "282"),
        ("Courier-BoldOblique", "282"),
    ];
    for (font, start) in faces {
        let mut doc = page();
        let ended = laid(
            "\u{e9}\u{b7}\u{2713}",
            font,
            10.0,
            0.0,
            1.0,
            TextAnchor::End,
        );
        assert_eq!(draw_shapes(&mut doc, 0, &[ended]).unwrap(), 1, "{font}");
        let content = drawn(&doc);
        assert!(
            content.contains(&format!("\n1 0 0 -1 {start} 400 Tm ")),
            "{font}: {content}"
        );
    }
}

#[test]
fn texts_painted_alike_share_a_graphics_state() {
    let mut doc = page();
    let shapes = [
        laid("a", "Helvetica", 12.0, 0.0, 0.5, TextAnchor::Start),
        laid("b", "Helvetica", 12.0, 30.0, 0.5, TextAnchor::Start),
        laid("c", "Helvetica", 12.0, 0.0, 0.25, TextAnchor::Start),
    ];
    draw_shapes(&mut doc, 0, &shapes).unwrap();
    let content = drawn(&doc);
    assert_eq!(content.matches("/GS0 gs").count(), 2, "{content}");
    assert_eq!(content.matches("/GS1 gs").count(), 1, "{content}");
    // Almost opaque is not opaque.
    let mut doc = page();
    let nearly = laid("d", "Helvetica", 12.0, 0.0, 0.999, TextAnchor::Start);
    draw_shapes(&mut doc, 0, &[nearly]).unwrap();
    assert!(drawn(&doc).starts_with("q /GS0 gs "));
}

#[test]
fn a_turn_an_opacity_or_an_anchor_that_cannot_be_taken_is_refused() {
    let refused = [
        laid("x", "Helvetica", 12.0, f64::NAN, 1.0, TextAnchor::Start),
        laid(
            "x",
            "Helvetica",
            12.0,
            f64::INFINITY,
            1.0,
            TextAnchor::Start,
        ),
        laid("x", "Helvetica", 12.0, 0.0, 1.5, TextAnchor::Start),
        laid("x", "Helvetica", 12.0, 0.0, -0.1, TextAnchor::Start),
        laid("x", "Helvetica", 12.0, 0.0, f64::NAN, TextAnchor::Start),
        // The widths of Times are not held: its middle and its end cannot be placed, were the
        // text empty.
        laid("x", "Times-Roman", 12.0, 0.0, 1.0, TextAnchor::Center),
        laid("", "tibo", 12.0, 0.0, 1.0, TextAnchor::End),
    ];
    for shape in refused {
        let mut doc = page();
        assert!(
            draw_shapes(&mut doc, 0, std::slice::from_ref(&shape)).is_err(),
            "{shape:?}"
        );
        assert!(forms(&doc).is_empty(), "nothing is drawn: {shape:?}");
    }
    // Times starts at its point, turned and painted through like any other.
    let mut doc = page();
    let times = laid("x", "Times-Roman", 12.0, 15.0, 0.5, TextAnchor::Start);
    assert!(draw_shapes(&mut doc, 0, &[times]).is_ok());
}

#[test]
fn a_link_covers_its_rectangle_on_the_page_as_it_shows() {
    let mut doc = page();
    doc.rotate_pages(&[(0, 1)]).unwrap();
    add_link(
        &mut doc,
        0,
        [80.0, 500.0, 200.0, 520.0],
        "https://example.org/",
    )
    .unwrap();
    let Some(Object::Array(annots)) = page_dict(&doc).get(b"Annots").cloned() else {
        panic!("no annotations");
    };
    let Object::Ref(id) = annots[0] else {
        panic!("not a reference");
    };
    let Some(Object::Dict(link)) = doc.object(id).unwrap() else {
        panic!("no link");
    };
    // Turned a quarter: shown x is user y, shown y user x.
    let rect: Vec<f64> = link
        .get(b"Rect")
        .and_then(Object::as_array)
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    assert_eq!(rect, [500.0, 80.0, 520.0, 200.0]);
    let Some(Object::Dict(action)) = link.get(b"A").cloned() else {
        panic!("no action");
    };
    assert_eq!(
        action.get(b"URI"),
        Some(&Object::String(b"https://example.org/".to_vec()))
    );
}
