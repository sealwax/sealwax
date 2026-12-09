//! Redacted where what a page shows is not simply its text: in soft masks, in the procedures of
//! Type 3 glyphs, with lines around the glyphs, at no size.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Read as _;

use sealwax_core::{Document, OpenOptions, Rect, SaveOptions, XrefFormat};
use sealwax_text::{PathRedaction, RedactOptions, Redacted, glyphs, redact};

const HELVETICA: &str = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";

fn stream(dict: &str, data: &str) -> String {
    let length = data.len();
    format!("<< {dict} /Length {length} >>\nstream\n{data}\nendstream")
}

/// A group of `content`, `more` in its dictionary.
fn group(more: &str, content: &str) -> String {
    let dict = "/Type /XObject /Subtype /Form /BBox [0 0 300 300] \
                /Group << /S /Transparency /CS /DeviceGray >>";
    stream(&format!("{dict} {more}"), content)
}

/// A page 300 wide and high, that draws `content` with `resources`; object 5 and on are `more`.
fn document(content: &str, resources: &str, more: &[String]) -> Document {
    pages(1, content, resources, more)
}

/// As [`document`], `count` times the same page.
fn pages(count: usize, content: &str, resources: &str, more: &[String]) -> Document {
    let page = "<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>";
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        format!(
            "<< /Type /Pages /Kids [3 0 R {}] /Count {count} /MediaBox [0 0 300 300] \
             /Resources << {resources} >> >>",
            page.repeat(count - 1)
        ),
        page.to_owned(),
        stream("", content),
    ];
    objects.extend_from_slice(more);
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut table = String::from("0000000000 65535 f \n");
    for (number, object) in (1..).zip(&objects) {
        table += &format!("{:010} 00000 n \n", out.len());
        out.extend_from_slice(format!("{number} 0 obj\n{object}\nendobj\n").as_bytes());
    }
    let (start, size) = (out.len(), objects.len() + 1);
    let end = format!(
        "xref\n0 {size}\n{table}trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n"
    );
    out.extend_from_slice(end.as_bytes());
    Document::open(out, &OpenOptions::default()).unwrap()
}

/// The streams of the redacted copy of `doc`, read.
fn contents(doc: &Document) -> String {
    let copy = doc.rebuilt_for_redaction().unwrap();
    let options = SaveOptions::default().xref(XrefFormat::Table);
    let saved = copy.save(&options).unwrap();
    let mut all = String::new();
    let mut rest = saved.as_slice();
    let find = |data: &[u8], text: &[u8]| data.windows(text.len()).position(|w| w == text);
    while let Some(start) = find(rest, b"stream\n") {
        rest = &rest[start + 7..];
        let end = find(rest, b"endstream").unwrap_or(rest.len());
        let mut read = Vec::new();
        let mut decoder = flate2::read::ZlibDecoder::new(&rest[..end]);
        if decoder.read_to_end(&mut read).is_err() {
            read = rest[..end].to_vec();
        }
        all += &String::from_utf8_lossy(&read);
        all.push('\n');
        rest = rest.get(end + 9..).unwrap_or_default();
    }
    all
}

fn redacted(doc: &mut Document, page: usize, area: [f64; 4], options: RedactOptions) -> Redacted {
    let [x1, y1, x2, y2] = area;
    let area = Rect::from_corners(x1, y1, x2, y2);
    redact(doc, page, &[area], &options).unwrap()
}

/// The glyphs of the first page and where each starts.
fn shown(doc: &Document) -> Vec<(String, f64)> {
    glyphs(doc, 0, false)
        .unwrap()
        .into_iter()
        .map(|glyph| (glyph.text.unwrap_or_default(), glyph.origin[0].round()))
        .collect()
}

const MASKED: &str = "1 g BT /F 20 Tf 50 100 Td (GONE) Tj 0 100 Td (KEPT) Tj ET";
/// Over the first of these two lines.
const FIRST_LINE: [f64; 4] = [40.0, 95.0, 200.0, 120.0];

/// What a mask shows, all that is painted through it shows.
#[test]
fn text_in_a_soft_mask_is_taken_out() {
    let fonts = format!("/Font << /F {HELVETICA} >>");
    let own = format!("/Resources << {fonts} >>");
    let state = "<< /SMask << /S /Luminosity /G 5 0 R >> >>";
    let set = "/M gs 0 0 300 300 re f";
    for (content, resources, more) in [
        (
            set,
            format!("/ExtGState << /M {state} >>"),
            vec![group(&own, MASKED)],
        ),
        // With the resources of the page.
        (
            set,
            format!("{fonts} /ExtGState << /M {state} >>"),
            vec![group("", MASKED)],
        ),
        (
            set,
            "/ExtGState 6 0 R".to_owned(),
            vec![
                group(&own, MASKED),
                "<< /M 7 0 R >>".to_owned(),
                "<< /SMask 8 0 R >>".to_owned(),
                "<< /S /Alpha /G 5 0 R >>".to_owned(),
            ],
        ),
        // Set in a form, whose matrix applies to it.
        (
            "/X Do",
            "/XObject << /X 6 0 R >>".to_owned(),
            vec![
                group(&own, &MASKED.replace("50 100", "0 0")),
                group(
                    &format!(
                        "/Matrix [1 0 0 1 50 100] /Resources << /ExtGState << /M {state} >> >>"
                    ),
                    set,
                ),
            ],
        ),
        // Drawn in turn by a form of the mask.
        (
            set,
            format!("/ExtGState << /M {state} >>"),
            vec![
                group("/Resources << /XObject << /X 6 0 R >> >>", "/X Do"),
                group(&own, MASKED),
            ],
        ),
    ] {
        let mut doc = document(content, &resources, &more);
        for paths in [PathRedaction::Touched, PathRedaction::Keep] {
            let options = RedactOptions::default().paths(paths);
            redacted(&mut doc, 0, FIRST_LINE, options);
        }
        let contents = contents(&doc);
        assert!(
            !contents.contains("(GONE)"),
            "{content} {more:?}: {contents}"
        );
        assert!(contents.contains("KEPT"), "{content} {more:?}: {contents}");
        assert!(
            !contents.contains("/M gs"),
            "{content} {more:?}: {contents}"
        );
    }
}

/// The same mask shows other text where another matrix places it.
#[test]
fn a_mask_is_redacted_where_it_is_set() {
    let own = format!("/Resources << /Font << /F {HELVETICA} >> >>");
    let state = "/ExtGState << /M << /SMask << /S /Luminosity /G 5 0 R >> >> >>";
    let set = "q /M gs Q q /M gs Q q 1 0 0 1 0 -100 cm /M gs Q q 1 0 0 1 0 50 cm /M gs Q";
    let mut doc = document(set, state, &[group(&own, MASKED)]);
    let found = redacted(&mut doc, 0, FIRST_LINE, RedactOptions::default());
    assert_eq!((found.glyphs, found.forms), (8, 2));
    let contents = contents(&doc);
    // One without the first line, one without the second, and the mask as it was.
    assert_eq!(contents.matches("(GONE)").count(), 2, "{contents}");
    assert_eq!(contents.matches("(KEPT)").count(), 2, "{contents}");
    assert_eq!(contents.matches("/M gs").count(), 1, "{contents}");
}

/// Each page keeps its own mask, however many times it is redacted.
#[test]
fn a_mask_is_redacted_for_one_page_at_a_time() {
    let own = format!("/Resources << /Font << /F {HELVETICA} >> >>");
    let state = "/ExtGState << /M << /SMask << /S /Luminosity /G 5 0 R >> >> >>";
    let content = "/M gs 0 0 300 300 re f";
    let options = RedactOptions::default().paths(PathRedaction::Keep);
    let mut doc = pages(2, content, state, &[group(&own, MASKED)]);
    assert_eq!(redacted(&mut doc, 0, FIRST_LINE, options).glyphs, 4);
    let other = contents(&doc);
    assert!(other.contains("(GONE)"), "{other}");
    assert_eq!(redacted(&mut doc, 0, FIRST_LINE, options).glyphs, 0);
    let second = [40.0, 195.0, 200.0, 220.0];
    assert_eq!(redacted(&mut doc, 0, second, options).glyphs, 4);
    assert_eq!(redacted(&mut doc, 1, FIRST_LINE, options).glyphs, 4);
    assert_eq!(redacted(&mut doc, 1, second, options).glyphs, 4);
    let contents = contents(&doc);
    for text in ["GONE", "KEPT", "474F4E45", "4B455054"] {
        assert!(!contents.contains(text), "{contents}");
    }
}

/// A shape of a soft mask under an area stays, but paints around the areas only: taken out, all
/// that is painted through the mask would go with it, there and elsewhere.
#[test]
fn a_shape_of_a_soft_mask_paints_around_the_areas() {
    let state = "/ExtGState << /M << /SMask << /S /Luminosity /G 5 0 R >> >> >>";
    // The area, where the matrix of each places it.
    let area = "40 95 m 200 95 l 200 120 l 40 120 l h W* n";
    let moved = "35 90 m 195 90 l 195 115 l 35 115 l h W* n";
    for (mask, shape, clip, after) in [
        ("0 0 300 300 re f", "0 0 300 300 re f Q", area, ""),
        ("0 0 100 300 re f", "0 0 100 300 re f Q", area, ""),
        ("60 100 9 9 re S", "60 100 9 9 re S Q", area, ""),
        (
            "1 0 0 1 5 5 cm 0 0 m 300 0 l 40 300 l f",
            "0 0 m 300 0 l 40 300 l f Q",
            moved,
            "",
        ),
        (
            "0 0 300 300 re W f",
            "0 0 300 300 re f Q",
            area,
            "Q 0 0 300 300 re W n",
        ),
    ] {
        let mut doc = document("/M gs", state, &[group("", mask)]);
        let found = redacted(&mut doc, 0, FIRST_LINE, RedactOptions::default());
        assert_eq!(found.paths, 1, "{mask}");
        let words = contents(&doc)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        for written in [clip, shape, after] {
            assert!(words.contains(written), "{mask}: {written} in {words}");
        }
        // The same on the page is under the area.
        let mut doc = document(mask, "", &[]);
        let found = redacted(&mut doc, 0, FIRST_LINE, RedactOptions::default());
        assert_eq!(found.paths, 1, "{mask}");
        assert!(!contents(&doc).contains("W*"), "{mask}");
    }
}

/// Nothing bounds a shading but the box of the font.
#[test]
fn a_type_3_glyph_that_paints_everywhere_is_in_the_box_of_its_font() {
    let shading = "<< /ShadingType 2 /ColorSpace /DeviceGray /Coords [0 0 1 0] /Function \
                   << /FunctionType 2 /Domain [0 1] /N 1 >> >>";
    for (font_box, above, taken) in [
        ("0 0 30 40", 138.0, 1),
        ("0 0 30 40", 142.0, 0),
        ("30 40 0 0", 142.0, 0),
        ("0 0 0 0", 142.0, 1),
    ] {
        let font = format!(
            "<< /Type /Font /Subtype /Type3 /FontMatrix [1 0 0 1 0 0] /FontBBox [{font_box}] \
             /FirstChar 65 /LastChar 65 /Widths [30] /Encoding << /Differences [65 /a] >> \
             /CharProcs << /a 5 0 R >> /Resources << /Shading << /S {shading} >> >> >>"
        );
        let content = "BT /T 1 Tf 50 100 Td (A) Tj ET";
        let fonts = format!("/Font << /T {font} >>");
        let mut doc = document(content, &fonts, &[stream("", "30 0 d0 /S sh")]);
        let area = [55.0, above, 70.0, above + 1.0];
        let found = redacted(&mut doc, 0, area, RedactOptions::default());
        assert_eq!(found.glyphs, taken, "{font_box} {above}");
    }
}

/// Three glyphs side by side from 50, each 30 wide, drawn by `procedure` in a font of `matrix`.
fn of_type_3(procedure: &str, matrix: &str) -> Document {
    let font = format!(
        "<< /Type /Font /Subtype /Type3 /FontMatrix [{matrix}] /FontBBox [0 0 0 0] /FirstChar 65 \
         /LastChar 65 /Widths [30] /Encoding << /Differences [65 /a] >> /CharProcs << /a 5 0 R >> \
         /Resources << /Font << /F {HELVETICA} >> >> >>"
    );
    document(
        "BT /T 1 Tf 50 100 Td (AAA) Tj ET",
        &format!("/Font << /T {font} >>"),
        &[stream("", procedure)],
    )
}

/// Fonts of pictures, as scanners and Ghostscript write them, are often of a matrix and a size of
/// 1: their glyphs are many ems high.
#[test]
fn a_type_3_glyph_is_where_its_procedure_draws() {
    let one = "1 0 0 1 0 0";
    let image = "BI /W 1 /H 1 /IM true /BPC 1 ID 0 EI";
    for (procedure, matrix, up_to) in [
        ("30 0 0 0 28 40 d1 0 0 28 40 re f".to_owned(), one, 140.0),
        // It announces less than it draws.
        ("30 0 0 0 1 1 d1 0 0 28 40 re f".to_owned(), one, 140.0),
        ("30 0 d0 0 0 28 40 re f".to_owned(), one, 140.0),
        (
            format!("30 0 0 0 28 40 d1 28 0 0 40 0 0 cm {image}"),
            one,
            140.0,
        ),
        ("30 0 d0 4 w 4 4 m 4 38 l S".to_owned(), one, 138.0),
        ("30 0 d0 4 w 2 J 4 4 m 4 38 l S".to_owned(), one, 140.0),
        (
            "30 0 d0 0 0 28 40 re W n 0 0 28 900 re f".to_owned(),
            one,
            140.0,
        ),
        ("30 0 d0 BT /F 50 Tf (I) Tj ET".to_owned(), one, 135.0),
        ("30 0 d0 0 0 28 20 re f".to_owned(), "1 0 0 2 0 0", 140.0),
        ("30 0 d0 0 0 28 20 re f".to_owned(), "1 0 0 1 0 20", 140.0),
    ] {
        for (from, taken) in [(up_to - 2.0, 1), (up_to + 2.0, 0)] {
            let mut doc = of_type_3(&procedure, matrix);
            let area = [81.0, from, 108.0, from + 1.0];
            let found = redacted(&mut doc, 0, area, RedactOptions::default());
            assert_eq!(found.glyphs, taken, "{procedure} {matrix} from {from}");
        }
    }
}

/// Half of its line is outside of a glyph.
#[test]
fn the_line_around_a_glyph_counts() {
    let fonts = format!("/Font << /F {HELVETICA} >>");
    // An H 14.4 high.
    for (mode, letter, area, taken) in [
        (0, "H", [50.0, 118.0, 70.0, 119.0], 0),
        (1, "H", [50.0, 118.0, 70.0, 119.0], 1),
        (2, "H", [50.0, 118.0, 70.0, 119.0], 1),
        (4, "H", [50.0, 118.0, 70.0, 119.0], 0),
        (1, "H", [50.0, 121.0, 70.0, 122.0], 0),
    ] {
        let content = format!("12 w {mode} Tr BT /F 20 Tf 50 100 Td ({letter}) Tj ET");
        let mut doc = document(&content, &fonts, &[]);
        let found = redacted(&mut doc, 0, area, RedactOptions::default());
        assert_eq!(found.glyphs, taken, "{content} {area:?}");
    }
}

/// The points of a star go further than half its line.
#[test]
fn the_points_of_the_line_around_a_glyph_count() {
    let fonts = "/Font << /F << /Type /Font /Subtype /Type1 /BaseFont /ZapfDingbats >> >>";
    for (join, taken) in [(0, 1), (1, 0)] {
        let content = format!("12 w {join} j 1 Tr BT /F 20 Tf 50 100 Td (H) Tj ET");
        let mut doc = document(&content, fonts, &[]);
        let above = [40.0, 124.0, 80.0, 128.0];
        let found = redacted(&mut doc, 0, above, RedactOptions::default());
        assert_eq!(found.glyphs, taken, "{content}");
    }
}

/// No adjustment moves text of size 0, and the space between its characters does.
#[test]
fn text_after_some_of_no_size_stays_where_it_was() {
    let fonts = format!("/Font << /F {HELVETICA} >>");
    for (content, gone) in [
        (
            "BT 20 100 Td 10 Tc /F 0 Tf (abc) Tj 0 Tc /F 20 Tf (KEPT) Tj ET",
            3,
        ),
        (
            "BT 20 100 Td 10 Tc 5 Tw /F 0 Tf [(a ) 900 (b)] TJ 0 Tc /F 20 Tf (KEPT) Tj ET",
            3,
        ),
        (
            "BT 20 100 Td 10 Tc 50 Tz /F 0 Tf (abcdef) Tj 0 Tc /F 20 Tf (KEPT) Tj ET",
            6,
        ),
        (
            "BT 20 100 Td /F 0 Tf 0 10 (abc) ' 0 10 (abc) \" 0 Tc /F 20 Tf (KEPT) Tj ET",
            6,
        ),
        (
            "BT 20 100 Td 10 Tc /F 0.00001 Tf (abc) Tj 0 Tc /F 20 Tf (KEPT) Tj ET",
            3,
        ),
        // Some of it is elsewhere.
        (
            "BT 20 100 Td 30 Tc /F 0 Tf (abcd) Tj 0 Tc /F 20 Tf (KEPT) Tj ET",
            1,
        ),
    ] {
        let mut doc = document(content, &fonts, &[]);
        let before = shown(&doc);
        let found = redacted(
            &mut doc,
            0,
            [10.0, 90.0, 48.0, 110.0],
            RedactOptions::default(),
        );
        assert_eq!(found.glyphs, gone, "{content}");
        let saved = doc.save(&SaveOptions::default()).unwrap();
        let after = shown(&Document::open(saved, &OpenOptions::default()).unwrap());
        // Those of no size are not found.
        let stays = after.len() == 4 && before.ends_with(&after);
        assert!(stays, "{content}: {before:?} {after:?}");
    }
}

/// The format places a path as it is built, hayro as it is painted.
#[test]
fn a_path_whose_matrix_changes_is_covered_at_either_place() {
    let options = RedactOptions::default().paths(PathRedaction::Covered);
    for (area, taken) in [
        ([95.0, 95.0, 125.0, 125.0], 1),
        ([-5.0, -5.0, 25.0, 25.0], 1),
        ([50.0, 50.0, 75.0, 75.0], 0),
        ([105.0, 95.0, 125.0, 125.0], 0),
    ] {
        let mut doc = document("q 1 0 0 1 100 100 cm 0 0 20 20 re Q f", "", &[]);
        assert_eq!(
            redacted(&mut doc, 0, area, options).paths,
            taken,
            "{area:?}"
        );
    }
}

/// hayro still paints with the pattern set before.
#[test]
fn a_pattern_outlives_a_colour_space_of_patterns() {
    let tile = format!(
        "/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 90 30] /XStep 90 \
         /YStep 30 /Resources << /Font << /F {HELVETICA} >> >>"
    );
    let tile = stream(&tile, "BT /F 14 Tf 2 10 Td (GONE) Tj ET");
    let spaces = "/ColorSpace << /A /Pattern /B [/Pattern /DeviceGray] /C [/CalGray << >>] >>";
    let resources = format!("/Pattern << /P 5 0 R >> {spaces}");
    let options = RedactOptions::default().paths(PathRedaction::Keep);
    for (set, taken) in [
        ("Pattern", 1),
        ("A", 1),
        ("B", 1),
        ("C", 0),
        ("DeviceGray", 0),
    ] {
        let content = format!("/Pattern cs /P scn /{set} cs 50 50 200 200 re f");
        let mut doc = document(&content, &resources, std::slice::from_ref(&tile));
        let found = redacted(&mut doc, 0, [60.0, 60.0, 90.0, 90.0], options);
        assert_eq!(found.paths, taken, "{set}");
        if taken == 1 {
            assert!(!contents(&doc).contains("(GONE)"), "{set}");
        }
    }
}

/// hayro stretches vertical glyphs by the horizontal scale too, but moves past them as if it were
/// 100.
#[test]
fn vertical_glyphs_are_as_wide_as_the_horizontal_scale_makes_them() {
    let fonts = "/Font << /V << /Type /Font /Subtype /Type0 /BaseFont /Helvetica \
                 /Encoding /Identity-V /DescendantFonts [<< /Type /Font /Subtype /CIDFontType2 \
                 /BaseFont /Helvetica /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) \
                 /Supplement 0 >> /DW 600 >>] >> >>";
    // hayro draws the glyph from 144 to 163, and from 134 to 189 three times as wide.
    for (scale, x, taken) in [(100, 175.0, 0), (300, 175.0, 1), (300, 195.0, 0)] {
        let content = format!("BT /V 20 Tf {scale} Tz 150 200 Td <0024> Tj ET");
        let mut doc = document(&content, fonts, &[]);
        let found = redacted(
            &mut doc,
            0,
            [x, 150.0, x + 1.0, 250.0],
            RedactOptions::default(),
        );
        assert_eq!(found.glyphs, taken, "{scale} {x}");
    }
}

/// hayro takes the last operands of an operator, and ignores those before.
#[test]
fn the_last_operand_is_the_one_drawn_with() {
    let fonts = format!("/Font << /F {HELVETICA} >>");
    let stars = "/Font << /F << /Type /Font /Subtype /Type1 /BaseFont /ZapfDingbats >> >>";
    for (set, fonts, area, taken) in [
        ("12 w 0 1 Tr", fonts.as_str(), [50.0, 118.0, 70.0, 119.0], 1),
        ("12 w 1 0 Tr", fonts.as_str(), [50.0, 118.0, 70.0, 119.0], 0),
        ("12 w 1 Tr 1 0 j", stars, [40.0, 124.0, 80.0, 128.0], 1),
        ("12 w 1 Tr 0 1 j", stars, [40.0, 124.0, 80.0, 128.0], 0),
        ("12 w 1 Tr 20 1 M", stars, [40.0, 124.0, 80.0, 128.0], 0),
    ] {
        let content = format!("{set} BT /F 20 Tf 50 100 Td (H) Tj ET");
        let mut doc = document(&content, fonts, &[]);
        let found = redacted(&mut doc, 0, area, RedactOptions::default());
        assert_eq!(found.glyphs, taken, "{content}");
    }
}

/// hayro draws the procedure of a Type 3 glyph with the line of the content around it.
#[test]
fn a_type_3_glyph_draws_with_the_line_around_it() {
    let font = "<< /Type /Font /Subtype /Type3 /FontMatrix [1 0 0 1 0 0] /FontBBox [0 0 0 0] \
                /FirstChar 65 /LastChar 65 /Widths [30] /Encoding << /Differences [65 /a] >> \
                /CharProcs << /a 5 0 R >> >>";
    for (width, above, taken) in [("", 105.0, 0), ("20 w", 105.0, 1), ("20 w", 112.0, 0)] {
        let content = format!("{width} BT /T 1 Tf 50 100 Td (A) Tj ET");
        let fonts = format!("/Font << /T {font} >>");
        let mut doc = document(&content, &fonts, &[stream("", "30 0 d0 0 0 m 30 0 l S")]);
        let area = [55.0, above, 70.0, above + 1.0];
        let found = redacted(&mut doc, 0, area, RedactOptions::default());
        assert_eq!(found.glyphs, taken, "{content} {above}");
    }
}

/// hayro draws a glyph of a font that is not embedded as wide as the font says it is.
#[test]
fn a_glyph_is_as_wide_as_the_font_says() {
    let font = "<< /Type /Font /Subtype /Type1 /BaseFont /Garamond /FirstChar 87 /LastChar 87 \
                /Widths [300] >>";
    let fonts = format!("/Font << /F {font} >>");
    for (x, taken) in [(55.0, 1), (60.0, 0), (66.0, 0)] {
        let mut doc = document("BT /F 20 Tf 50 100 Td (W) Tj ET", &fonts, &[]);
        let found = redacted(
            &mut doc,
            0,
            [x, 95.0, x + 1.0, 120.0],
            RedactOptions::default(),
        );
        assert_eq!(found.glyphs, taken, "{x}");
    }
}

/// The entries of `key` in the resources of the first page of `doc`, saved and read again.
fn page_names(doc: &Document, key: &[u8]) -> sealwax_core::Dict {
    let saved = doc.save(&SaveOptions::default()).unwrap();
    let doc = Document::open(saved, &OpenOptions::default()).unwrap();
    let resolved = |object: &sealwax_core::Object| match object {
        sealwax_core::Object::Ref(id) => doc.object(*id).unwrap().unwrap(),
        other => other.clone(),
    };
    let page = doc.object(doc.page_ids()[0].unwrap()).unwrap().unwrap();
    let resources = resolved(page.as_dict().unwrap().get(b"Resources").unwrap());
    let named = resolved(resources.as_dict().unwrap().get(key).unwrap());
    named.as_dict().unwrap().clone()
}

/// A Type 3 glyph without resources draws with those of the page: a name both draw by stands for
/// what was written in place of what it named, which would still be reached.
#[test]
fn a_type_3_glyph_keeps_the_names_it_borrows() {
    let font = "<< /Type /Font /Subtype /Type3 /FontMatrix [1 0 0 1 0 0] /FontBBox [0 0 30 30] \
                /FirstChar 65 /LastChar 65 /Widths [30] /Encoding << /Differences [65 /a] >> \
                /CharProcs << /a 6 0 R >> >>";
    let image = stream(
        "/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceGray \
         /BitsPerComponent 8 /Filter /ASCIIHexDecode",
        "004080ff>",
    );
    let own = format!("/Resources << /Font << /F {HELVETICA} >> >>");
    let state = "<< /SMask << /S /Luminosity /G 5 0 R >> >>";
    for (drawn, named, more, key, again) in [
        (
            "q 100 0 0 100 50 50 cm /N Do Q",
            "/XObject << /N 5 0 R >>",
            image,
            &b"XObject"[..],
            "SwImage0",
        ),
        (
            "/N gs 0 0 300 300 re f",
            &*format!("/ExtGState << /N {state} >>"),
            group(&own, MASKED),
            b"ExtGState",
            "SwRedacted0",
        ),
    ] {
        let content = format!("q {drawn} Q BT /T 1 Tf 200 250 Td (A) Tj ET");
        let resources = format!("{named} /Font << /T {font} >>");
        let procedure = stream("", "30 0 d0 q 30 0 0 30 0 0 cm /N Do /N gs Q");
        let mut doc = document(&content, &resources, &[more, procedure]);
        redacted(
            &mut doc,
            0,
            [60.0, 100.0, 70.0, 110.0],
            RedactOptions::default(),
        );
        let names = page_names(&doc, key);
        let (Some(kept), Some(written)) = (names.get(b"N"), names.get(again.as_bytes())) else {
            panic!("{content}: {names:?}");
        };
        assert_eq!(kept, written, "{content}");
    }
}

/// What is painted after text that clips shows through its glyphs only: without any, hayro sets no
/// clip, and all would show.
#[test]
fn text_that_clipped_clips_nothing_once_taken_out() {
    let fonts = format!("/Font << /F {HELVETICA} >>");
    // Two letters from 50 to 117, the first to 81.
    let both = [40.0, 95.0, 130.0, 130.0];
    let first = [40.0, 95.0, 70.0, 130.0];
    for (mode, area, nothing) in [
        (7, both, true),
        (4, both, true),
        (7, first, false),
        (0, both, false),
        (3, both, false),
    ] {
        let content = format!("{mode} Tr BT /F 40 Tf 50 100 Td (OO) Tj ET 0 0 300 300 re f");
        let mut doc = document(&content, &fonts, &[]);
        let found = redacted(&mut doc, 0, area, RedactOptions::default());
        assert!(found.glyphs > 0, "{content}");
        let words = contents(&doc)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(
            words.contains("ET 0 0 0 0 re W n"),
            nothing,
            "{content}: {words}"
        );
    }
}

/// A point moved to and left draws nothing: a path is not taken out for one under an area.
#[test]
fn a_point_moved_to_and_left_is_not_drawn() {
    for content in [
        "1 0 0 rg 10 10 m 50 10 l 50 50 l h 200 200 m f",
        "1 0 0 RG 5 w 10 10 m 50 10 l 200 200 m S",
        "1 0 0 rg 200 200 m 10 10 40 40 re f",
        "1 0 0 rg 200 200 m 210 210 m 10 10 m 50 10 l 50 50 l f",
    ] {
        let mut doc = document(content, "", &[]);
        let options = RedactOptions::default();
        let found = redacted(&mut doc, 0, [190.0, 190.0, 220.0, 220.0], options);
        assert_eq!(found.paths, 0, "{content}");
        let found = redacted(&mut doc, 0, [0.0, 0.0, 60.0, 60.0], options);
        assert_eq!(found.paths, 1, "{content}");
    }
}

/// Text of no size set by a graphics state, or by the content that draws a form: the space
/// between its characters still moves what follows.
#[test]
fn text_of_no_size_set_elsewhere_stays_where_it_was() {
    let resources = "/Font << /F 5 0 R >> /ExtGState << /G << /Font [5 0 R 0] >> >> \
                     /XObject << /X 6 0 R >>";
    let form = stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 300 300] /Resources << /Font << /F 5 0 R >> >>",
        "BT 20 100 Td 10 Tc (abc) Tj 0 Tc /F 20 Tf (KEPT) Tj ET",
    );
    for content in [
        "BT 20 100 Td 10 Tc /G gs (abc) Tj 0 Tc /F 20 Tf (KEPT) Tj ET",
        "BT 20 100 Td 10 Tc /F 5 Tf /G gs (abc) Tj 0 Tc /F 20 Tf (KEPT) Tj ET",
        "BT /F 0 Tf ET /X Do",
    ] {
        let mut doc = document(content, resources, &[HELVETICA.to_owned(), form.clone()]);
        let before = shown(&doc);
        let found = redacted(
            &mut doc,
            0,
            [10.0, 90.0, 48.0, 110.0],
            RedactOptions::default(),
        );
        assert_eq!(found.glyphs, 3, "{content}");
        let saved = doc.save(&SaveOptions::default()).unwrap();
        let after = shown(&Document::open(saved, &OpenOptions::default()).unwrap());
        let kept = |shown: &[(String, f64)]| shown.iter().find(|(text, _)| text == "K").cloned();
        assert_eq!(
            kept(&after),
            kept(&before),
            "{content}: {before:?} {after:?}"
        );
    }
}
