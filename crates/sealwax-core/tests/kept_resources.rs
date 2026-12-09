//! A redacted copy keeps the resources its contents name, and those alone: the others may hold what
//! was redacted, and nothing shows them.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use sealwax_core::{Document, OpenOptions, SaveOptions, XrefFormat};

const FORM: &str = "/Type /XObject /Subtype /Form /BBox [0 0 9 9]";

fn stream(dict: &str, data: &str) -> String {
    let length = data.len();
    format!("<< {dict} /Length {length} >>\nstream\n{data}\nendstream")
}

fn open(data: Vec<u8>) -> Document {
    Document::open(data, &OpenOptions::default()).unwrap()
}

fn saved(doc: &Document, xref: XrefFormat) -> Vec<u8> {
    doc.save(&SaveOptions::default().xref(xref)).unwrap()
}

fn contains(data: &[u8], text: &str) -> bool {
    data.windows(text.len())
        .any(|found| found == text.as_bytes())
}

/// The copies of a document whose page 3 has `page` and draws `content`, object 5 and on being
/// `more`, in the clear: of the document as it is, and with its objects in object streams.
fn copies(tree: &str, page: &str, content: &str, more: &[&str]) -> [Vec<u8>; 2] {
    let tree = format!("<< /Type /Pages /Kids [3 0 R] /Count 1 {tree} >>");
    let page =
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] /Contents 4 0 R {page} >>");
    let content = stream("", content);
    let mut objects = vec![
        (1, "<< /Type /Catalog /Pages 2 0 R >>"),
        (2, tree.as_str()),
        (3, page.as_str()),
        (4, content.as_str()),
    ];
    objects.extend((5..).zip(more.iter().copied()));
    let doc = open(common::pdf(&objects, false));
    let packed = open(saved(&doc, XrefFormat::Stream));
    [doc, packed].map(|doc| saved(&doc.rebuilt_for_redaction().unwrap(), XrefFormat::Table))
}

/// Check what the copies have of `KEPT` and `GONE`, each written in an object of its own.
#[track_caller]
fn check(tree: &str, page: &str, content: &str, more: &[&str]) {
    for copy in copies(tree, page, content, more) {
        assert!(contains(&copy, "KEPT"), "lost: {tree} {page} {content}");
        assert!(!contains(&copy, "GONE"), "left: {tree} {page} {content}");
    }
}

#[test]
fn property_lists_no_content_names_stay_behind() {
    let lists = ["<< /ActualText (KEPT) >>", "<< /ActualText (GONE) >>"];
    let direct = "/Properties << /A << /ActualText (KEPT) >> /B << /ActualText (GONE) >> >>";
    let named = "/Properties << /A 5 0 R /B 6 0 R >>";
    for content in ["/Span /A BDC n EMC", "/Span /A DP", "/Span /A BDC ) n EMC"] {
        for properties in [direct, named] {
            let resources = format!("/Resources << {properties} >>");
            check("", &resources, content, &lists);
            // Those of the pages above it.
            check(&resources, "", content, &lists);
        }
        let elsewhere = [
            lists[0],
            lists[1],
            "<< /A 5 0 R /B 6 0 R >>",
            "<< /Properties 7 0 R >>",
        ];
        check(
            "",
            "/Resources << /Properties 7 0 R >>",
            content,
            &elsewhere,
        );
        check("", "/Resources 8 0 R", content, &elsewhere);
        check("/Resources 8 0 R", "", content, &elsewhere);
    }
}

/// The same name is another's in the resources of a form.
#[test]
fn a_name_counts_for_the_resources_it_is_looked_for_in() {
    let own = format!("{FORM} /Resources << /Properties << /A 6 0 R >> >>");
    let form = stream(&own, "/Span /A BDC n EMC");
    let more = [
        form.as_str(),
        "<< /ActualText (KEPT) >>",
        "<< /ActualText (GONE) >>",
    ];
    let resources = "/Resources << /XObject << /X 5 0 R >> /Properties << /A 7 0 R >> >>";
    check("", resources, "/X Do", &more);
}

#[test]
fn fonts_states_and_colours_no_content_names_stay_behind() {
    for (entry, operator) in [("Font", "1 Tf"), ("ExtGState", "gs"), ("ColorSpace", "cs")] {
        let more = match entry {
            "ColorSpace" => [
                "[/Separation /KEPT /DeviceGray 7 0 R]",
                "[/Separation /GONE /DeviceGray 7 0 R]",
            ],
            _ => ["<< /Name /KEPT >>", "<< /Name /GONE >>"],
        };
        let more = [more[0], more[1], "<< /FunctionType 2 /Domain [0 1] /N 1 >>"];
        let resources = format!("/Resources << /{entry} << /A 5 0 R /B 6 0 R >> >>");
        check("", &resources, &format!("/A {operator}"), &more);
    }
    // No content names the colour space that stands for a device's.
    let resources = "/Resources << /ColorSpace << /DefaultGray 5 0 R /B 6 0 R >> >>";
    let more = [
        "[/Separation /KEPT /DeviceGray 7 0 R]",
        "[/Separation /GONE /DeviceGray 7 0 R]",
    ];
    check("", resources, "0 g", &more);
}

#[test]
fn entries_of_resources_no_standard_defines_stay_behind() {
    let resources =
        "/Resources << /Properties << /A 5 0 R >> /Private 6 0 R /Old << /X 6 0 R >> >>";
    let more = ["<< /ActualText (KEPT) >>", "<< /Text (GONE) >>"];
    check("", resources, "/Span /A BDC n EMC", &more);
    // Read for something else before it is known to be resources.
    let form = stream(
        &format!("{FORM} /Zero 7 0 R /Resources 7 0 R"),
        "/Span /A BDC n EMC",
    );
    let more = [
        more[0],
        more[1],
        "<< /Properties << /A 5 0 R >> /Private 6 0 R >>",
        &form,
    ];
    check(
        "",
        "/Other 7 0 R /Resources << /XObject << /X 8 0 R >> >>",
        "/X Do",
        &more,
    );
}

/// A glyph may be the drawing of a word.
#[test]
fn glyphs_no_text_shows_stay_behind_with_what_they_draw() {
    let image = |marker: &str| {
        let sides = "/Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8";
        stream(&format!("{sides} /ColorSpace /DeviceGray"), marker)
    };
    let font = |procedures: &str, encoding: &str, resources: &str| {
        format!(
            "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1 1] /FontMatrix [1 0 0 1 0 0] \
             /CharProcs {procedures} /Encoding {encoding} /FirstChar 97 /LastChar 98 \
             /Widths [1 1] {resources} >>"
        )
    };
    let names = "<< /Differences [97 /a /b] >>";
    let direct = "<< /a 6 0 R /b 7 0 R >>";
    let own = "/Resources << /XObject << /I 8 0 R /J 9 0 R >> >>";
    let (kept, gone) = (image("KEPT"), image("GONE"));
    let (a, b) = (stream("", "1 0 d0 /I Do"), stream("", "1 0 d0 /J Do"));
    let with = |font: &str, page: &str, content: &str| {
        let more = [font, &a, &b, &kept, &gone, direct, "/Type3"];
        copies("", page, content, &more)
    };
    let fonts = "/Font << /T 5 0 R >>";
    let around = format!("/Resources << {fonts} /XObject << /I 8 0 R /J 9 0 R >> >>");
    let page = format!("/Resources << {fonts} >>");
    for (font, page) in [
        (font(direct, names, own), &page),
        (font("10 0 R", names, own), &page),
        (font(direct, names, ""), &around),
        (
            font(direct, names, own).replace("/Subtype /Type3", "/Subtype 11 0 R"),
            &page,
        ),
    ] {
        for shown in ["(a) Tj", "[(a) 1 (a)] TJ", "q Q (a) '", "0 0 (a) \""] {
            for copy in with(&font, page, &format!("/T 1 Tf {shown}")) {
                assert!(
                    contains(&copy, "KEPT") && !contains(&copy, "GONE"),
                    "{shown} {font}"
                );
            }
        }
        // All of them when which are shown is not known.
        for content in [
            format!("{} n /T 1 Tf (a) Tj", "0 ".repeat(40)),
            "/T 1 Tf (c) Tj".into(),
        ] {
            for copy in with(&font, page, &content) {
                assert!(
                    contains(&copy, "KEPT") && contains(&copy, "GONE"),
                    "{content} {font}"
                );
            }
        }
    }
}

/// A file or a sound was not redacted with the page it is attached to.
#[test]
fn what_is_attached_to_an_annotation_stays_behind() {
    let icon = stream(FORM, "n% KEPT");
    let gone = stream("", "GONE");
    for (subtype, attached) in [
        (
            "FileAttachment",
            "/FS << /Type /Filespec /F (a) /EF << /F 6 0 R >> >>",
        ),
        ("FileAttachment", "/FS 7 0 R"),
        (
            "Link",
            "/A << /S /Launch /F << /F (a) /EF 8 0 R /RF << /F [(a) 6 0 R] >> >> >>",
        ),
        ("Sound", "/Sound 6 0 R"),
    ] {
        let annotation = format!(
            "/Annots [<< /Type /Annot /Subtype /{subtype} /Rect [0 0 9 9] /AP << /N 5 0 R >> \
             {attached} >>]"
        );
        let more = [
            icon.as_str(),
            &gone,
            "<< /Type /Filespec /F (a) /EF 8 0 R >>",
            "<< /F 6 0 R >>",
        ];
        check("", &annotation, "n", &more);
    }
}

/// hayro does not draw a form again in itself; another reader may, once.
#[test]
fn a_form_that_leads_back_to_another_keeps_its_name() {
    let form = |name: &str, other: u32| {
        let own = format!("{FORM} /Resources << /XObject << /{name} {other} 0 R >> >>");
        stream(&own, &format!("n /{name} Do"))
    };
    let resources = "/Resources << /XObject << /X 5 0 R >> >>";
    for copy in copies(
        "",
        resources,
        "/X Do",
        &[&form("First", 6), &form("Second", 5)],
    ) {
        assert!(contains(&copy, "/XObject << /First ") && contains(&copy, "/XObject << /Second "));
    }
}

/// Colour spaces, shadings and images should not name those of the resources, and some readers look
/// for them there.
#[test]
fn a_colour_space_another_names_is_kept() {
    let kept = "[/Separation /KEPT /DeviceGray 7 0 R]";
    let gone = "[/Separation /GONE /DeviceGray 7 0 R]";
    let function = "<< /FunctionType 2 /Domain [0 1] /N 1 >>";
    let spaces = |more: &str| format!("/ColorSpace << /A 5 0 R /B 6 0 R {more} >>");
    let image = |space: &str| {
        let dict = "/Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8";
        stream(&format!("{dict} /ColorSpace {space}"), "a")
    };
    let shading = "<< /ShadingType 2 /Coords [0 0 9 9] /ColorSpace /A /Function 7 0 R >>";
    for (content, resources, drawn) in [
        ("/C cs", spaces("/C [/Indexed /A 0 <00>]"), String::new()),
        ("/C cs", spaces("/C [/Pattern /A]"), String::new()),
        (
            "/C cs",
            spaces("/C /D /D [/Pattern [/Pattern /A]]"),
            String::new(),
        ),
        (
            "/S sh",
            format!("{} /Shading << /S 8 0 R >>", spaces("")),
            shading.to_owned(),
        ),
        (
            "/P scn",
            format!(
                "{} /Pattern << /P << /PatternType 2 /Shading 8 0 R >> >>",
                spaces("")
            ),
            shading.to_owned(),
        ),
        (
            "/X Do",
            format!("{} /XObject << /X 8 0 R >>", spaces("")),
            image("[/Indexed /A 0 <00>]"),
        ),
        (
            "/X Do",
            format!("{} /XObject << /X 8 0 R >>", spaces("")),
            image("/A"),
        ),
        (
            "BI /W 1 /H 1 /BPC 8 /CS [/I /A 0 <00>] ID a EI",
            spaces(""),
            String::new(),
        ),
        // In a form that has no resources of its own, or others.
        (
            "/X Do",
            format!("{} /XObject << /X 8 0 R >>", spaces("/C [/Pattern /A]")),
            stream(FORM, "/C cs"),
        ),
        (
            "/X Do",
            format!("{} /XObject << /X 8 0 R >>", spaces("")),
            stream(
                &format!("{FORM} /Resources << /ColorSpace << /C [/Pattern /A] >> >>"),
                "/C cs",
            ),
        ),
    ] {
        let drawn = if drawn.is_empty() {
            "null"
        } else {
            drawn.as_str()
        };
        let resources = format!("/Resources << {resources} >>");
        check("", &resources, content, &[kept, gone, function, drawn]);
    }
}

/// An entry given twice is taken out twice.
#[test]
fn private_data_given_twice_stay_behind() {
    let form = format!("{FORM} /PieceInfo << /A (GONE) >> /PieceInfo << /B (GONE) >>");
    let form = stream(&form, "/KEPT gs");
    check(
        "",
        "/Resources << /XObject << /X 5 0 R >> >>",
        "/X Do",
        &[&form],
    );
}

/// Each name taken out made the others be sorted again.
#[test]
fn many_resources_no_content_names_are_taken_out_at_once() {
    let mut names = String::new();
    for name in 0..20_000 {
        names += &format!("/G{name} << /Name /GONE >> ");
    }
    let resources = format!("/Resources << /ExtGState << /G << /Name /KEPT >> {names} >> >>");
    let start = std::time::Instant::now();
    check("", &resources, "/G gs", &[]);
    assert!(
        start.elapsed() < std::time::Duration::from_secs(60),
        "{:?}",
        start.elapsed()
    );
}
