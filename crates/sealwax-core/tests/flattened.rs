//! What goes with a flattening another engine makes: page boxes written on the pages, the form
//! taken out after, and a redacted copy rebuilt of its pages alone.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use sealwax_core::{Document, Error, Object, OpenOptions, SaveOptions, XrefFormat};

fn open(data: Vec<u8>) -> Document {
    Document::open(data, &OpenOptions::default()).unwrap()
}

fn stream(dict: &str, data: &str) -> String {
    format!(
        "<< {dict} /Length {} >>\nstream\n{data}\nendstream",
        data.len()
    )
}

/// Every object of `doc`, saved with a cross-reference table, in the clear.
fn saved(doc: &Document) -> Vec<u8> {
    doc.save(&SaveOptions::default().xref(XrefFormat::Table))
        .unwrap()
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

fn page(doc: &Document, index: usize) -> sealwax_core::Dict {
    let id = doc.page_ids()[index].unwrap();
    match doc.object(id).unwrap() {
        Some(Object::Dict(page)) => page,
        other => panic!("not a page: {other:?}"),
    }
}

#[test]
fn inherited_boxes_and_rotation_are_written_on_each_page() {
    // A Legal page tree with a crop box and a quarter turn; the second page has its own box.
    let mut doc = open(common::pdf(
        &[
            (1, "<< /Type /Catalog /Pages 2 0 R >>"),
            (
                2,
                "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 612 1008] \
                 /CropBox [10 10 600 1000] /Rotate 90 >>",
            ),
            (3, "<< /Type /Page /Parent 2 0 R >>"),
            (
                4,
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /CropBox [0 0 300 300] \
                 /Rotate 0 >>",
            ),
        ],
        false,
    ));
    let before = doc.geometry();
    assert_eq!(doc.own_page_boxes().unwrap(), 1);
    let first = page(&doc, 0);
    let numbers = |key: &[u8]| -> Vec<f64> {
        first
            .get(key)
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_f64().unwrap())
            .collect()
    };
    assert_eq!(numbers(b"MediaBox"), [0.0, 0.0, 612.0, 1008.0]);
    assert_eq!(numbers(b"CropBox"), [10.0, 10.0, 600.0, 1000.0]);
    assert_eq!(first.get(b"Rotate").and_then(Object::as_i64), Some(90));
    let after = open(saved(&doc));
    assert_eq!(after.geometry(), before);
    // A document whose pages inherit nothing is left as it is.
    let mut plain = open(saved(&doc));
    assert_eq!(plain.own_page_boxes().unwrap(), 0);
    assert!(!plain.is_modified());
}

/// One page with a widget flagged `flags`, a link, and a form holding the widget's field.
fn flattened_elsewhere(flags: u32) -> Document {
    open(common::pdf(
        &[
            (
                1,
                "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R] >> >>",
            ),
            (2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
            (
                3,
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Annots [5 0 R 6 0 R] >>",
            ),
            (
                5,
                &format!(
                    "<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /V (FIELDVALUE) \
                     /Rect [10 10 100 30] /F {flags} >>"
                ),
            ),
            (
                6,
                "<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] \
                 /A << /S /URI /URI (https://example.org) >> >>",
            ),
        ],
        false,
    ))
}

#[test]
fn after_a_flattening_hidden_widgets_and_the_form_go() {
    for flags in [2, 32, 34] {
        let mut doc = flattened_elsewhere(flags);
        assert_eq!(doc.clear_flattened_form().unwrap(), 1, "{flags}");
        let bytes = saved(&doc);
        assert!(!contains(&bytes, "FIELDVALUE"), "{flags}: the value stayed");
        assert!(!contains(&bytes, "AcroForm"));
        assert!(contains(&bytes, "https://example.org"), "the link stays");
    }
    // A visible widget: the flattening did not happen; nothing is changed.
    let mut doc = flattened_elsewhere(4);
    assert!(matches!(
        doc.clear_flattened_form(),
        Err(Error::NotFlattened { page: 1 })
    ));
    assert!(!doc.is_modified());
}

#[test]
fn redaction_marks_are_found() {
    let marked = |subtype: &str| {
        open(common::pdf(
            &[
                (1, "<< /Type /Catalog /Pages 2 0 R >>"),
                (2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
                (
                    3,
                    &format!(
                        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] \
                         /Annots [<< /Type /Annot /Subtype /{subtype} /Rect [0 0 10 10] >>] >>"
                    ),
                ),
            ],
            false,
        ))
    };
    assert!(marked("Redact").has_redaction_marks().unwrap());
    assert!(!marked("Square").has_redaction_marks().unwrap());
}

#[test]
#[expect(clippy::too_many_lines)]
fn a_redacted_copy_keeps_its_pages_and_nothing_that_may_hide_what_was_redacted() {
    let content = stream("", "/OC /Layer BDC BT (PAGECONTENT) Tj ET EMC");
    let piece = stream("", "BT (OLDPAGE) Tj ET");
    let thumb = stream(
        "/Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8",
        "OLDTHUMB",
    );
    let xmp = stream("/Type /Metadata /Subtype /XML", "SECRETXMP");
    let hidden = stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 10 10]",
        "BT (HIDDENANNOT) Tj ET",
    );
    let widget = stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 10 10]",
        "BT (WIDGETLOOK) Tj ET",
    );
    let doc = open(common::pdf_with_trailer(
        &[
            (
                1,
                "<< /Type /Catalog /Pages 2 0 R /Metadata 11 0 R /Outlines 12 0 R \
                 /Names << /EmbeddedFiles << /Names [(SECRETFILE) 13 0 R] >> >> \
                 /AcroForm << /Fields [8 0 R] >> \
                 /OCProperties << /OCGs [20 0 R] /D << /OFF [20 0 R] >> >> >>",
            ),
            (2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
            (
                3,
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R \
                 /Resources << /Properties << /Layer 20 0 R >> >> /PieceInfo << /App << \
                 /Private 5 0 R >> >> /Thumb 6 0 R /AA << /O << /S /JavaScript /JS (SECRETJS) >> >> \
                 /Annots [7 0 R 8 0 R 9 0 R] >>",
            ),
            (4, &content),
            (5, &piece),
            (6, &thumb),
            (
                7,
                "<< /Type /Annot /Subtype /Square /Rect [0 0 10 10] /F 2 /AP << /N 15 0 R >> >>",
            ),
            (
                8,
                "<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /V (SECRETVALUE) \
                 /Rect [10 10 100 30] /F 4 /AP << /N 16 0 R >> >>",
            ),
            (
                9,
                "<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] \
                 /A << /S /URI /URI (https://example.org) >> >>",
            ),
            (10, "<< /Title (SECRETINFO) >>"),
            (11, &xmp),
            (12, "<< /Type /Outlines /Count 0 >>"),
            (13, "<< /Type /Filespec /F (SECRETFILE.txt) >>"),
            (15, &hidden),
            (16, &widget),
            (20, "<< /Type /OCG /Name (Layer) >>"),
        ],
        false,
        "/Info 10 0 R",
    ));
    let rebuilt = doc.rebuilt_for_redaction().unwrap();
    let bytes = saved(&rebuilt);
    assert!(contains(&bytes, "PAGECONTENT"));
    assert!(contains(&bytes, "https://example.org"), "the link stays");
    for secret in [
        "OLDPAGE",
        "OLDTHUMB",
        "SECRETJS",
        "SECRETXMP",
        "SECRETINFO",
        "SECRETFILE",
        "SECRETVALUE",
        "WIDGETLOOK",
        "HIDDENANNOT",
    ] {
        assert!(!contains(&bytes, secret), "{secret} kept");
    }
    // The layer turned off is still off: the catalog's /OFF and the page's /Properties name one
    // object.
    let rebuilt = open(bytes);
    let catalog = rebuilt.object(rebuilt.catalog_id()).unwrap().unwrap();
    let properties = catalog.as_dict().unwrap().get(b"OCProperties").unwrap();
    let off = properties
        .as_dict()
        .unwrap()
        .get(b"D")
        .unwrap()
        .as_dict()
        .unwrap()
        .get(b"OFF")
        .unwrap()
        .as_array()
        .unwrap()[0]
        .as_ref_id()
        .unwrap();
    let page = page(&rebuilt, 0);
    let layer = page
        .get(b"Resources")
        .unwrap()
        .as_dict()
        .unwrap()
        .get(b"Properties")
        .unwrap()
        .as_dict()
        .unwrap()
        .get(b"Layer")
        .unwrap()
        .as_ref_id()
        .unwrap();
    assert_eq!(off, layer);
    assert!(!page.contains_key(b"PieceInfo") && !page.contains_key(b"Thumb"));
    assert_eq!(page.get(b"Annots").unwrap().as_array().unwrap().len(), 1);
}

/// Everything the pages draw comes along, whatever draws it; what only their resources name does
/// not.
#[test]
fn a_redacted_copy_keeps_the_streams_the_pages_draw_and_no_other() {
    let image = |marker: &str| {
        stream(
            "/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray \
             /BitsPerComponent 8",
            marker,
        )
    };
    let form = |content: &str| stream("/Type /XObject /Subtype /Form /BBox [0 0 9 9]", content);
    // Past 33 operands hayro reads no further: another reader may.
    let content = format!(
        "/Draws Do /Glyphs gs BT (a) Tj ET /Masked gs /Pattern cs /Tile scn 0 0 9 9 re f {} n \
         /Unread Do",
        "0 ".repeat(40)
    );
    let pattern = "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 9 9] /XStep 9 /YStep 9";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 200 200] /Resources 5 0 R >>"
            .to_owned(),
        "<< /Type /Page /Parent 2 0 R /Contents 6 0 R /Annots [7 0 R] >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R >>".to_owned(),
        "<< /XObject << /Draws 8 0 R /InForm 9 0 R /InGlyph 10 0 R /InMask 11 0 R /InTile 12 0 R \
         /Unread 13 0 R /Gone 14 0 R /GoneForm 15 0 R >> /Pattern << /Tile 16 0 R /GoneTile 17 0 R >> \
         /ExtGState << /Glyphs << /Font [18 0 R 9] >> /Masked << /SMask << /S /Alpha /G 19 0 R >> >> \
         >> >>"
            .to_owned(),
        stream("", &content),
        "<< /Type /Annot /Subtype /Square /Rect [0 0 9 9] /AP << /N 20 0 R /D 21 0 R >> >>"
            .to_owned(),
        form("/InForm Do /Draws Do"),
        image("KEPT-FORM"),
        image("KEPT-GLYPH"),
        image("KEPT-MASK"),
        image("KEPT-TILE"),
        image("KEPT-UNREAD"),
        image("GONE-IMAGE"),
        form("(GONE-FORM) Tj"),
        stream(pattern, "/InTile Do"),
        stream(pattern, "(GONE-TILE) Tj"),
        "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1 1] /FontMatrix [1 0 0 1 0 0] \
         /CharProcs << /a 22 0 R >> /Encoding << /Differences [97 /a] >> /FirstChar 97 \
         /LastChar 97 /Widths [1] >>"
            .to_owned(),
        form("/InMask Do"),
        form("(KEPT-NORMAL) Tj"),
        form("(KEPT-DOWN) Tj"),
        stream("", "1 0 d0 /InGlyph Do"),
    ];
    let numbered: Vec<(u32, &str)> = (1..).zip(objects.iter().map(String::as_str)).collect();
    let doc = open(common::pdf(&numbered, false));
    let bytes = saved(&doc.rebuilt_for_redaction().unwrap());
    for kept in ["FORM", "GLYPH", "MASK", "TILE", "UNREAD", "NORMAL", "DOWN"] {
        assert!(contains(&bytes, &format!("KEPT-{kept}")), "{kept} lost");
    }
    assert!(!contains(&bytes, "GONE-"));
}

/// A document of a page with `content` and `resources`, object 5 and on being `more`.
fn document(content: &str, resources: &str, more: &[String]) -> Document {
    let page = format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] /Contents 4 0 R \
         /Resources << {resources} >> >>"
    );
    let content = stream("", content);
    let mut objects = vec![
        (1, "<< /Type /Catalog /Pages 2 0 R >>"),
        (2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        (3, page.as_str()),
        (4, content.as_str()),
    ];
    objects.extend((5..).zip(more.iter().map(String::as_str)));
    open(common::pdf(&objects, false))
}

/// The copy of such a document, in the clear.
fn rebuilt(content: &str, resources: &str, more: &[String]) -> Vec<u8> {
    let doc = document(content, resources, more);
    saved(&doc.rebuilt_for_redaction().unwrap())
}

/// The fonts are written in the resources: both have the number of the page. What follows 33
/// operands, hayro does not read: the glyphs and the soft mask another reader may draw stay too.
#[test]
fn a_redacted_copy_keeps_what_each_font_and_state_draws() {
    let image = |marker: &str| {
        stream(
            "/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray \
             /BitsPerComponent 8",
            marker,
        )
    };
    let font = |glyph: u32, image: u32| {
        format!(
            "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1 1] /FontMatrix [1 0 0 1 0 0] \
             /CharProcs << /a {glyph} 0 R >> /Encoding << /Differences [97 /a] >> /FirstChar 97 \
             /LastChar 97 /Widths [1] /Resources << /XObject << /Im {image} 0 R >> >> >>"
        )
    };
    let resources = format!(
        "/Font << /One {} /Two {} >> /ExtGState << /Masked << /SMask << /S /Alpha /G 9 0 R >> >> >>",
        font(5, 6),
        font(7, 8)
    );
    let objects = [
        stream("", "1 0 d0 /Im Do"),
        image("KEPT-ONE"),
        stream("", "1 0 d0 /Im Do"),
        image("KEPT-TWO"),
        stream(
            "/Type /XObject /Subtype /Form /BBox [0 0 9 9]",
            "(KEPT-MASK) Tj",
        ),
    ];
    let drawn = "BT /One 9 Tf (a) Tj /Two 9 Tf (a) Tj ET /Masked gs 0 0 9 9 re f";
    let unread = format!("{} n {drawn}", "0 ".repeat(40));
    for content in [drawn, &unread] {
        let bytes = rebuilt(content, &resources, &objects);
        for kept in ["KEPT-ONE", "KEPT-TWO", "KEPT-MASK"] {
            assert!(contains(&bytes, kept), "{kept} lost: {content}");
        }
    }
}

/// A form hayro draws, and another reader may, is told from what it has when its type is in
/// another object, is given twice or is missing.
#[test]
fn a_redacted_copy_leaves_undrawn_forms_behind_whatever_their_type_says() {
    for subtype in [
        "/Subtype /Form",
        "/Subtype 6 0 R",
        "/Subtype /Form /Subtype /Other",
        "/Subtype /Other /Subtype /Form",
        "",
    ] {
        let form = stream(&format!("{subtype} /BBox [0 0 9 9]"), "(GONE) Tj");
        let objects = [form, "/Form".to_owned()];
        let bytes = rebuilt("n", "/XObject << /X 5 0 R >>", &objects);
        assert!(!contains(&bytes, "GONE"), "{subtype}");
    }
}

const FORM: &str = "/Type /XObject /Subtype /Form /BBox [0 0 9 9]";

/// An image a copy has if it has `DRAWN`.
fn drawn_image(subtype: &str) -> String {
    let sized = "/Type /XObject /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8";
    stream(&format!("{sized} {subtype}"), "DRAWN")
}

/// Other readers look in the resources around it for what a content does not find in its own. A
/// form starts with the font of what draws it.
#[test]
fn a_redacted_copy_keeps_what_is_found_in_the_resources_around() {
    let procset = "/Resources << /ProcSet [/PDF] >>";
    let font = |resources: &str| {
        format!(
            "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1 1] /FontMatrix [1 0 0 1 0 0] \
             /CharProcs << /a 7 0 R >> /Encoding << /Differences [97 /a] >> /FirstChar 97 \
             /LastChar 97 /Widths [1] {resources} >>"
        )
    };
    let glyph = stream("", "1 0 d0 /Im Do");
    let nested = format!("{FORM} /Resources << /XObject << /In 7 0 R >> >>");
    let tiling = "/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 9 9] \
                  /XStep 9 /YStep 9";
    let (x, f, p) = (
        "/XObject << /X 5 0 R /Im 6 0 R >>",
        "/Font << /T 5 0 R >>",
        "/Pattern << /P 5 0 R >>",
    );
    let im = "/XObject << /Im 6 0 R >>";
    for (content, resources, first, third) in [
        (
            "/X Do",
            x.to_owned(),
            stream(&format!("{FORM} {procset}"), "/Im Do"),
            None,
        ),
        (
            "/X Do",
            x.to_owned(),
            stream(&format!("{FORM} {procset}"), "/Im Do] n"),
            None,
        ),
        (
            "/X Do /X Do",
            x.to_owned(),
            stream(&nested, "/In Do"),
            Some(stream(FORM, "/Im Do")),
        ),
        (
            "/T 1 Tf (a) Tj",
            format!("{f} {im}"),
            font(procset),
            Some(glyph.clone()),
        ),
        (
            "/T 1 Tf /Y Do",
            format!("{f} /XObject << /Y 8 0 R >>"),
            font(""),
            Some(glyph),
        ),
        (
            "/Pattern cs /P scn",
            format!("{p} {im}"),
            stream(&format!("{tiling} {procset}"), "/Im Do"),
            None,
        ),
    ] {
        let shows = stream(&format!("{FORM} /Resources << {im} >>"), "(a) Tj");
        let more = [
            first,
            drawn_image("/Subtype /Image"),
            third.unwrap_or_default(),
            shows,
        ];
        assert!(
            contains(&rebuilt(content, &resources, &more), "DRAWN"),
            "{content}"
        );
    }
}

/// What a form does not find is looked for once, however many times it is drawn.
#[test]
fn a_redacted_copy_of_a_form_drawn_many_times_takes_no_time() {
    let missing: String = (0..1_000).map(|name| format!("/N{name} Do ")).collect();
    let form = stream(&format!("{FORM} /Resources << >>"), &missing);
    let start = std::time::Instant::now();
    rebuilt(
        &"/X Do ".repeat(100_000),
        "/XObject << /X 5 0 R >>",
        &[form],
    );
    assert!(start.elapsed().as_secs() < 5);
}

/// An appearance without resources has those of its page.
#[test]
fn a_redacted_copy_keeps_what_an_appearance_draws() {
    let im = "/XObject << /Im 6 0 R >>";
    let annotation = "<< /Type /Annot /Subtype /Stamp /Rect [0 0 9 9] /AP << /N 5 0 R >> >>";
    let resources = format!("{im} >> /Annots [{annotation}] /Group <<");
    let more = [stream(FORM, "/Im Do"), drawn_image("/Subtype /Image")];
    assert!(contains(&rebuilt("", &resources, &more), "DRAWN"));
}

/// Another reader may draw what does not say what it is.
#[test]
fn a_redacted_copy_keeps_what_is_drawn_without_a_type() {
    let copy = rebuilt("/Im Do", "/XObject << /Im 5 0 R >>", &[drawn_image("")]);
    assert!(contains(&copy, "DRAWN"));
}

/// A halftone has the sides of an image, and is none.
#[test]
fn a_redacted_copy_keeps_halftones() {
    let halftone = stream("/Type /Halftone /HalftoneType 6 /Width 1 /Height 1", "DOTS");
    let resources = "/ExtGState << /G << /HT 5 0 R >> >>";
    assert!(contains(&rebuilt("/G gs", resources, &[halftone]), "DOTS"));
}

/// What applications keep next to what is drawn may be the text as it was: a form of a public
/// document held it in its `/PieceInfo`.
#[test]
fn a_redacted_copy_leaves_private_data_behind_wherever_it_is() {
    let private = || stream("", "SECRET");
    for entries in [
        "/PieceInfo << /App << /Private 6 0 R >> >>",
        "/PieceInfo 7 0 R",
        "/Metadata 6 0 R",
        "/OPI << /2.0 << /Type /OPI /MainImage (SECRET) >> >>",
        "/Ref << /F (SECRET) /Page 0 >>",
        "/AF [<< /Type /Filespec /F (a) /EF << /F 6 0 R >> >>]",
        "/AF 8 0 R",
        "/AF 9 0 R",
        "/Group << /S /Transparency /PieceInfo << /Private 6 0 R >> >>",
    ] {
        let more = [
            stream(&format!("{FORM} {entries}"), "n"),
            private(),
            "<< /App << /Private 6 0 R >> >>".to_owned(),
            "<< /Type /Filespec /F (a) /EF << /F 6 0 R >> >>".to_owned(),
            "[8 0 R]".to_owned(),
        ];
        let copy = rebuilt("/X Do", "/XObject << /X 5 0 R >>", &more);
        assert!(!contains(&copy, "SECRET"), "{entries}");
    }
    for (tag, list) in [
        ("Artwork", "/Metadata 5 0 R"),
        ("AF", "/MCAF [6 0 R]"),
        ("AF", "/AF 6 0 R"),
    ] {
        let more = [
            private(),
            "<< /Type /Filespec /F (a) /EF << /F 5 0 R >> >>".to_owned(),
        ];
        for resources in [
            format!("/Properties << /MC0 << {list} >> >>"),
            "/Properties << /MC0 7 0 R >>".to_owned(),
            "/Properties 8 0 R".to_owned(),
        ] {
            let more = [
                &more[..],
                &[format!("<< {list} >>"), "<< /MC0 7 0 R >>".to_owned()],
            ]
            .concat();
            let copy = rebuilt(&format!("/{tag} /MC0 BDC EMC"), &resources, &more);
            assert!(!contains(&copy, "SECRET"), "{list}: {resources}");
        }
    }
    // A pattern has its shading under the name of those of resources.
    let pattern = "/Pattern << /P << /PatternType 2 /Shading << /ShadingType 2 /PieceInfo 5 0 R >> \
                   >> >>";
    let copy = rebuilt("/Pattern cs /P scn", pattern, &[private()]);
    assert!(!contains(&copy, "SECRET"));
}

/// What is drawn may have the names of private data.
#[test]
fn a_redacted_copy_keeps_resources_named_as_private_data() {
    for name in ["PieceInfo", "Metadata", "OPI", "AF"] {
        let resources = format!(
            "/XObject << /{name} 5 0 R >> /Font << /{name} << /Type /Font /Subtype /Type1 \
             /BaseFont /NAMED >> >>"
        );
        let copy = rebuilt(
            &format!("/{name} Do /{name} 1 Tf"),
            &resources,
            &[stream(FORM, "n% DRAWN")],
        );
        assert!(
            contains(&copy, "DRAWN") && contains(&copy, "NAMED"),
            "{name}"
        );
        // Without a type, in the resources or elsewhere.
        for (resources, kind) in [
            ("/ExtGState << /NAME << /CA 0.123 >> >>", "0.123"),
            ("/ExtGState 9 0 R", "0.123"),
            ("/ExtGState 10 0 R", "0.123"),
            (
                "/Font << /NAME << /Subtype /Type1 /BaseFont /NAMED >> >>",
                "NAMED",
            ),
            ("/Font 5 0 R", "NAMED"),
            ("/ColorSpace 6 0 R", "NAMED"),
            ("/Shading 7 0 R", "NAMED"),
        ] {
            let more = [
                "<< /NAME << /Subtype /Type1 /BaseFont /NAMED >> >>",
                "<< /NAME [/Separation /NAMED /DeviceGray 8 0 R] >>",
                "<< /NAME << /ShadingType 2 /ColorSpace /NAMED >> >>",
                "<< /FunctionType 2 /Domain [0 1] /N 1 >>",
                "<< /NAME << /CA 0.123 >> >>",
                "<< /NAME 11 0 R >>",
                "<< /CA 0.123 >>",
            ];
            let more = more.map(|object| object.replace("/NAME ", &format!("/{name} ")));
            let copy = rebuilt(
                &format!("/{name} gs /{name} 1 Tf /{name} cs /{name} sh"),
                &resources.replace("/NAME ", &format!("/{name} ")),
                &more,
            );
            assert!(contains(&copy, kind), "{name}: {resources}");
        }
    }
}

/// What a content that cannot be decoded draws is not known: what it alone may draw may be what was
/// redacted, and no copy is made.
#[test]
fn a_redacted_copy_is_not_made_of_what_only_unreadable_content_may_draw() {
    let unreadable = |resources: &str| {
        let dict = format!("{FORM} /Filter /JPXDecode {resources}");
        stream(&dict, "not an image")
    };
    let copy = |content: &str, resources: &str, form: String| {
        let more = [form, stream(FORM, "n% DRAWN"), stream(FORM, "n% SECRET")];
        let doc = document(content, resources, &more);
        doc.rebuilt_for_redaction().map(|copy| saved(&copy))
    };
    for (content, resources, form) in [
        ("/U Do", "/XObject << /U 5 0 R /S 7 0 R >>", unreadable("")),
        (
            "/U Do",
            "/XObject << /U 5 0 R >>",
            unreadable("/Resources << /XObject << /S 7 0 R >> >>"),
        ),
        (
            "/U Do",
            "/XObject << /U 5 0 R >>",
            unreadable("/Resources << /Properties << /P << /ActualText (SECRET) >> >> >>"),
        ),
    ] {
        let refused = copy(content, resources, form);
        assert!(
            matches!(refused, Err(Error::Unsupported { .. })),
            "{resources}"
        );
    }
    // Nothing is in doubt when the form names nothing, or what others draw.
    for (content, resources, form) in [
        (
            "/U Do",
            "/XObject << /U 5 0 R /S 7 0 R >>",
            unreadable("/Resources << >>"),
        ),
        (
            "/U Do /D Do",
            "/XObject << /U 5 0 R /D 6 0 R >>",
            unreadable(""),
        ),
        (
            "/U Do /D Do",
            "/XObject << /U 5 0 R /D 6 0 R /S 7 0 R >>",
            unreadable("/Resources << /XObject << /Other 6 0 R >> >>"),
        ),
    ] {
        let copy = copy(content, resources, form).unwrap();
        assert!(contains(&copy, "not an image"), "{resources}");
        assert!(!contains(&copy, "SECRET"), "{resources}");
        let drawn =
            contains(&copy, "DRAWN") && (!resources.contains("/D ") || contains(&copy, "/D "));
        assert_eq!(drawn, content.contains("/D Do"), "{resources}");
    }
}

/// A form another engine flattened: its signature field 4, painted and taken out of the page,
/// still holds the signature 5, which `/Perms` names; `/DSS` (6) holds a certificate when
/// `signed`. Without `signed`, the field 4 is a text field and the catalog has neither.
fn flattened_form(signed: bool) -> Vec<u8> {
    let catalog = if signed {
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] /SigFlags 3 >> \
         /Perms << /DocMDP 5 0 R >> /DSS 6 0 R >>"
    } else {
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] >> >>"
    };
    let field = if signed {
        "<< /Type /Annot /Subtype /Widget /FT /Sig /T (Seal) /V 5 0 R /Rect [0 0 0 0] >>"
    } else {
        "<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /V (a value) /Rect [0 0 0 0] >>"
    };
    let certificate = stream("", "SIGNER-CERTIFICATE");
    common::pdf(
        &[
            (1, catalog),
            (2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
            (3, "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>"),
            (4, field),
            (
                5,
                "<< /Type /Sig /ByteRange [0 1 2 3] /Contents (SIGNATURE-VALUE) >>",
            ),
            (6, "<< /Certs [7 0 R] >>"),
            (7, &certificate),
        ],
        false,
    )
}

#[test]
fn a_signed_form_another_engine_flattened_goes_with_its_lock_and_validation_data() {
    let mut doc = open(flattened_form(true));
    assert_eq!(doc.clear_flattened_form().unwrap(), 0);
    assert!(
        doc.is_redacted(),
        "an incremental save would keep the signature"
    );
    let pdf = saved(&doc);
    assert!(!contains(&pdf, "SIGNATURE-VALUE") && !contains(&pdf, "SIGNER-CERTIFICATE"));
    let doc = open(pdf);
    let catalog = match doc.object(doc.catalog_id()).unwrap() {
        Some(Object::Dict(catalog)) => catalog,
        other => panic!("no catalog: {other:?}"),
    };
    for key in [&b"AcroForm"[..], b"Perms", b"DSS"] {
        assert!(!catalog.contains_key(key));
    }
}

#[test]
fn an_unsigned_form_another_engine_flattened_can_still_be_saved_incrementally() {
    let mut doc = open(flattened_form(false));
    doc.clear_flattened_form().unwrap();
    assert!(!doc.is_redacted());
    assert!(doc.save_incremental().is_ok());
}

#[test]
fn a_form_that_cannot_be_read_counts_as_signed_when_it_goes() {
    // The field 8 is nested deeper than sealwax reads: whether it is signed is not known.
    let nested = format!("{}1{}", "[".repeat(300), "]".repeat(300));
    let data = common::pdf(
        &[
            (
                1,
                "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [8 0 R] >> >>",
            ),
            (2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
            (3, "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>"),
            (8, &nested),
        ],
        false,
    );
    let mut doc = open(data);
    doc.clear_flattened_form().unwrap();
    assert!(doc.is_redacted());
}

#[test]
fn taking_the_form_out_past_the_deadline_says_so() {
    let options = OpenOptions::default()
        .limits(sealwax_core::Limits::default().timeout(std::time::Duration::from_millis(50)));
    let mut doc = Document::open(flattened_form(false), &options).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(matches!(doc.remove_form(), Err(Error::Timeout)));
}
