//! One page rendered to a colour PNG: its size, what shows on it, and its bounds.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashMap;

use sealwax_annots::{
    AnnotationKind, FillValue, NewAnnotation, NewField, NewFieldKind, add_annotation, add_field,
    fill_fields, flatten, photos_document,
};
use sealwax_core::{Document, Error as PdfError, Limits, OpenOptions, SaveOptions};
use sealwax_raster::{Clip, Error, RenderOptions, release_cache, render, render_png};

const SCAN: &[u8] = include_bytes!("data/scan-16x16.jpg");

/// A PDF of `objects`, numbered from 1, the first the catalog.
fn build(objects: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (index, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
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
    out
}

fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut out = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    out.extend_from_slice(data);
    out.extend_from_slice(b"\nendstream");
    out
}

/// One page drawing `content`, `page` added to its dictionary, `catalog` to the catalog's, and
/// `extra` objects from number 5 on.
fn document(content: &[u8], page: &str, catalog: &str, extra: &[Vec<u8>]) -> Vec<u8> {
    let mut objects = vec![
        format!("<< /Type /Catalog /Pages 2 0 R {catalog} >>").into_bytes(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!("<< /Type /Page /Parent 2 0 R /Contents 4 0 R {page} >>").into_bytes(),
        stream("", content),
    ];
    objects.extend_from_slice(extra);
    build(&objects)
}

struct Image {
    width: u32,
    height: u32,
    rgb: Vec<u8>,
}

impl Image {
    fn decode(png_bytes: &[u8]) -> Self {
        let decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
        let mut reader = decoder.read_info().unwrap();
        let mut rgb = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut rgb).unwrap();
        assert_eq!(info.color_type, png::ColorType::Rgb);
        assert_eq!(info.bit_depth, png::BitDepth::Eight);
        rgb.truncate(info.buffer_size());
        Self {
            width: info.width,
            height: info.height,
            rgb,
        }
    }

    fn at(&self, x: u32, y: u32) -> [u8; 3] {
        let at = usize::try_from((y * self.width + x) * 3).unwrap();
        [self.rgb[at], self.rgb[at + 1], self.rgb[at + 2]]
    }

    /// Pixels darker than light gray within `[x1, x2) x [y1, y2)`.
    fn dark(&self, x1: u32, y1: u32, x2: u32, y2: u32) -> usize {
        (y1..y2)
            .flat_map(|y| (x1..x2).map(move |x| (x, y)))
            .filter(|&(x, y)| self.at(x, y).iter().any(|c| *c < 128))
            .count()
    }
}

fn open(data: Vec<u8>) -> Document {
    Document::open(data, &OpenOptions::default()).unwrap()
}

#[test]
fn a_rotated_page_with_an_offset_crop_box_has_the_size_it_shows() {
    // Crop box 500 x 700 at (50, 70), turned a quarter: shown 700 x 500. Red over the crop box's
    // left half, blue outside the crop box.
    let doc = open(document(
        b"1 0 0 rg 50 70 250 700 re f 0 0 1 rg 0 0 50 800 re f",
        "/MediaBox [0 0 600 800] /CropBox [50 70 550 770] /Rotate 90",
        "",
        &[],
    ));
    let scale = 150.0 / 72.0;
    let image = Image::decode(&render_png(&doc, 0, scale).unwrap());
    // 700 x 150 / 72 = 1458.33 and 500 x 150 / 72 = 1041.67, rounded up as MuPDF and PDFium do.
    assert_eq!((image.width, image.height), (1459, 1042));
    // Turned clockwise, the crop box's left edge is on top.
    assert_eq!(image.at(729, 10), [255, 0, 0]);
    assert_eq!(image.at(729, 1030), [255, 255, 255]);
    // A side a hair over a whole number of pixels takes no more.
    let doc = open(document(b"", "/MediaBox [0 0 100.0004 50.7]", "", &[]));
    let image = Image::decode(&render_png(&doc, 0, 1.0).unwrap());
    assert_eq!((image.width, image.height), (100, 51));
    assert!(
        image.rgb.chunks(3).all(|p| p != [0, 0, 255]),
        "nothing outside the crop box shows"
    );
}

#[test]
fn a_scanned_page_shows_its_jpeg() {
    let doc = open(document(
        b"q 200 0 0 300 0 0 cm /Scan Do Q",
        "/MediaBox [0 0 200 300] /Resources << /XObject << /Scan 5 0 R >> >>",
        "",
        &[stream(
            "/Type /XObject /Subtype /Image /Width 16 /Height 16 /ColorSpace /DeviceRGB \
             /BitsPerComponent 8 /Filter /DCTDecode",
            SCAN,
        )],
    ));
    let image = Image::decode(&render_png(&doc, 0, 1.0).unwrap());
    assert_eq!((image.width, image.height), (200, 300));
    // The scan's blue, away from its light diagonal.
    let [r, g, b] = image.at(180, 20);
    assert!(r < 80 && g < 100 && b > 120, "{:?}", [r, g, b]);
}

#[test]
fn a_filled_field_shows_its_value_and_the_document_is_left_as_it_is() {
    let form = document(
        b"",
        "/MediaBox [0 0 300 200] /Annots [5 0 R]",
        "/AcroForm << /Fields [5 0 R] /DA (/Helv 0 Tf 0 g) /DR << /Font << /Helv 6 0 R >> >> >>",
        &[
            b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /Rect [20 80 280 120] /F 4 >>"
                .to_vec(),
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
                .to_vec(),
        ],
    );
    let mut doc = open(form);
    let empty = Image::decode(&render_png(&doc, 0, 2.0).unwrap());
    assert_eq!(empty.dark(40, 160, 560, 240), 0);
    let values = HashMap::from([("name".to_owned(), FillValue::Text("Alpha".to_owned()))]);
    fill_fields(&mut doc, &values).unwrap();
    // The field's rectangle, y from the top at 2 pixels a point: rows 160 to 240.
    let filled = Image::decode(&render_png(&doc, 0, 2.0).unwrap());
    assert!(filled.dark(40, 160, 560, 240) > 100);
    assert_eq!(filled.dark(0, 0, 600, 150), 0, "nothing else drawn");
    // Rendering changed nothing: the value is still the only change.
    assert!(doc.is_modified());
}

#[test]
fn past_the_pixel_bound_a_scale_or_a_page_is_refused_by_name() {
    let data = document(b"", "/MediaBox [0 0 600 800]", "", &[]);
    let mut limits = Limits::default();
    limits.max_render_pixels = 1_000_000;
    let doc = Document::open(data, &OpenOptions::default().limits(limits)).unwrap();
    // 600 x 800 at scale 1: 480,000 pixels; at 2: 1,920,000.
    assert!(render_png(&doc, 0, 1.0).is_ok());
    assert!(matches!(
        render_png(&doc, 0, 2.0),
        Err(Error::Pdf(PdfError::LimitExceeded {
            what: "max_render_pixels"
        }))
    ));
    // A side past what an image holds, whatever the bound.
    let doc = open(document(b"", "/MediaBox [0 0 600 800]", "", &[]));
    assert!(matches!(
        render_png(&doc, 0, 100.0),
        Err(Error::Pdf(PdfError::LimitExceeded {
            what: "max_render_pixels"
        }))
    ));
    for scale in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(matches!(
            render_png(&doc, 0, scale),
            Err(Error::Pdf(PdfError::InvalidArgument { what: "scale" }))
        ));
    }
    assert!(matches!(
        render_png(&doc, 1, 1.0),
        Err(Error::Pdf(PdfError::InvalidArgument { what: "page index" }))
    ));
}

/// What refuses a page of 100 x 100 points drawing `content` at scale 1 with `resources`, object
/// 5 being `extra`, when drawing it may take `max_bytes`.
fn refused(content: &str, resources: &str, extra: &[u8], max_bytes: u64) -> Option<&'static str> {
    let page = format!("/MediaBox [0 0 100 100] /Resources << {resources} >>");
    let data = document(content.as_bytes(), &page, "", &[extra.to_vec()]);
    let mut limits = Limits::default();
    limits.max_render_bytes = max_bytes;
    let doc = Document::open(data, &OpenOptions::default().limits(limits)).unwrap();
    match render_png(&doc, 0, 1.0) {
        Ok(_) => None,
        Err(Error::Pdf(PdfError::LimitExceeded { what })) => Some(what),
        Err(other) => panic!("{other:?}"),
    }
}

/// A pattern whose cell, `side` points wide and high, is repeated every `step`.
fn pattern(side: u32, step: u32) -> Vec<u8> {
    stream(
        &format!(
            "/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /Resources << >> \
             /BBox [0 0 {side} {side}] /XStep {step} /YStep {step}"
        ),
        b"1 0 0 rg 0 0 1 1 re f",
    )
}

/// A triangle mesh over the page.
fn mesh() -> Vec<u8> {
    stream(
        "/ShadingType 4 /ColorSpace /DeviceGray /BitsPerCoordinate 8 /BitsPerComponent 8 \
         /BitsPerFlag 8 /Decode [0 100 0 100 0 1]",
        &[0, 0, 0, 0, 0, 255, 0, 0, 0, 0, 255, 0],
    )
}

/// The renderer keeps the pixels of all a page draws until it is done: 40,000 bytes for anything
/// that covers these 10,000 pixels, each time it is drawn.
#[test]
fn what_drawing_a_page_keeps_is_bounded_each_time_it_is_drawn() {
    let gray = "/Type /XObject /Subtype /Image /ColorSpace /DeviceGray /BitsPerComponent 8";
    let image = stream(&format!("{gray} /Width 100 /Height 100"), &[0; 10_000]);
    for (drawn, resources, extra) in [
        (
            "q 100 0 0 100 0 0 cm /X Do Q ",
            "/XObject << /X 5 0 R >>",
            image,
        ),
        (
            "/Pattern cs /X scn 0 0 100 100 re f ",
            "/Pattern << /X 5 0 R >>",
            pattern(100, 200),
        ),
        ("/X sh ", "/Shading << /X 5 0 R >>", mesh()),
    ] {
        let times = |times| drawn.repeat(times);
        assert_eq!(
            refused(&times(2), resources, &extra, 400_000),
            None,
            "{drawn}"
        );
        assert_eq!(
            refused(&times(10), resources, &extra, 400_000),
            Some("max_render_bytes"),
            "{drawn}"
        );
        assert_eq!(
            refused(&times(10), resources, &extra, 800_000),
            None,
            "{drawn}"
        );
    }
}

/// A mesh over these 10,000 pixels keeps 4 bytes for each, but takes 16 more while it is sampled.
#[test]
fn sampling_a_shading_is_counted_with_what_it_keeps() {
    let resources = "/Shading << /X 5 0 R >>";
    assert_eq!(
        refused("/X sh", resources, &mesh(), 150_000),
        Some("max_render_bytes")
    );
    assert_eq!(refused("/X sh", resources, &mesh(), 250_000), None);
}

#[test]
fn a_pattern_is_counted_over_the_area_it_paints() {
    let small = "/Pattern cs /X scn 10 10 5 5 re f ".repeat(100);
    let resources = "/Pattern << /X 5 0 R >>";
    assert_eq!(
        refused(&small, resources, &pattern(100, 200), 400_000),
        None
    );
}

#[test]
fn decoding_an_image_is_counted_whatever_the_size_it_shows() {
    let resources = "/XObject << /X 5 0 R >>";
    let image = stream(
        "/Type /XObject /Subtype /Image /ColorSpace /DeviceGray /BitsPerComponent 8 \
         /Width 1000 /Height 1000",
        &[0; 1_000_000],
    );
    let dot = "q 1 0 0 1 0 0 cm /X Do Q ";
    assert_eq!(
        refused(dot, resources, &image, 1_000_000),
        Some("max_render_bytes")
    );
    // Its pixels are let go once it is drawn: many take no more than one.
    assert_eq!(refused(&dot.repeat(20), resources, &image, 4_000_000), None);
    // Off the page, it is not decoded.
    let off = "q 1 0 0 1 200 200 cm /X Do Q ";
    assert_eq!(refused(off, resources, &image, 1_000_000), None);
}

/// hayro reads the short names first, in an image that is not written in the content too.
#[test]
fn an_image_is_counted_by_the_entries_hayro_reads() {
    let image = |entries: &str| {
        stream(
            &format!("/Type /XObject /Subtype /Image /Width 1000 /Height 1000 {entries}"),
            &[0; 4_000_000],
        )
    };
    let refused = |entries: &str| {
        let resources = "/XObject << /X 5 0 R >>";
        refused(
            "q 1 0 0 1 0 0 cm /X Do Q",
            resources,
            &image(entries),
            4_000_000,
        )
    };
    let gray = "/ColorSpace /DeviceGray /BitsPerComponent 8";
    assert_eq!(refused(gray), None);
    assert_eq!(
        refused(&format!("{gray} /CS /DeviceCMYK /BPC 4")),
        Some("max_render_bytes")
    );
}

/// The header of a JPEG 2000 image of `side` x `side` pixels and `components`, without its data.
fn jpeg2000(side: u32, components: u16) -> Vec<u8> {
    let mut out = vec![0xff, 0x4f, 0xff, 0x51];
    out.extend((38 + 3 * components).to_be_bytes());
    out.extend([0, 0]);
    for value in [side, side, 0, 0, side, side, 0, 0] {
        out.extend(value.to_be_bytes());
    }
    out.extend(components.to_be_bytes());
    out.extend([7, 1, 1].repeat(usize::from(components)));
    // How it is coded, at one resolution; how it is quantized; its first tile.
    out.extend([0xff, 0x52, 0, 12, 0, 0, 0, 1, 0, 0, 4, 4, 0, 1]);
    out.extend([0xff, 0x5c, 0, 4, 0x40, 0x40]);
    out.extend([
        0xff, 0x90, 0, 10, 0, 0, 0, 0, 0, 0, 0, 1, 0xff, 0x93, 0xff, 0xd9,
    ]);
    out
}

/// The file of a JPEG 2000 image whose last of `components` is its opacity.
fn jpeg2000_with_alpha(side: u32, components: u16) -> Vec<u8> {
    let part = |kind: &[u8; 4], data: &[u8]| -> Vec<u8> {
        let length = u32::try_from(data.len() + 8).unwrap().to_be_bytes();
        [&length[..], kind, data].concat()
    };
    let mut channels = components.to_be_bytes().to_vec();
    for channel in 0..components {
        let is_last = channel + 1 == components;
        for value in [
            channel,
            u16::from(is_last),
            if is_last { 0 } else { channel + 1 },
        ] {
            channels.extend(value.to_be_bytes());
        }
    }
    [
        part(b"jP  ", &[0x0d, 0x0a, 0x87, 0x0a]),
        part(b"ftyp", b"jp2 \0\0\0\0jp2 "),
        // Said to be sRGB, whatever its components.
        part(
            b"jp2h",
            &[
                part(b"colr", &[1, 0, 0, 0, 0, 0, 16]),
                part(b"cdef", &channels),
            ]
            .concat(),
        ),
        part(b"jp2c", &jpeg2000(side, components)),
    ]
    .concat()
}

/// hayro panics on an opacity after 255 colours, which ends the program where none is caught.
#[test]
fn an_image_of_256_channels_is_refused_before_it_is_decoded() {
    let content = "q 100 0 0 100 0 0 cm /X Do Q";
    let refused = |components| {
        let dict = "/Type /XObject /Subtype /Image /Width 8 /Height 8 /BitsPerComponent 8 \
                    /ColorSpace /DeviceGray /Filter /JPXDecode";
        let image = stream(dict, &jpeg2000_with_alpha(8, components));
        refused(content, "/XObject << /X 5 0 R >>", &image, u64::MAX)
    };
    assert_eq!(refused(2), None);
    assert_eq!(refused(255), None);
    assert_eq!(refused(256), Some("image components"));
}

/// A blank JBIG2 image of `side` x `side` pixels.
fn jbig2(side: u32) -> Vec<u8> {
    let mut out = vec![0, 0, 0, 0, 0x30, 0, 1, 0, 0, 0, 19];
    out.extend(side.to_be_bytes());
    out.extend(side.to_be_bytes());
    out.extend([0; 11]);
    out
}

/// A JPEG 2000 or JBIG2 image is decoded to the size its data give it.
#[test]
fn an_image_counts_at_the_size_its_own_data_give_it() {
    let hexed = |data: &[u8]| -> Vec<u8> {
        data.iter()
            .flat_map(|byte| format!("{byte:02x}").into_bytes())
            .chain(*b">")
            .collect()
    };
    let declared = "/Type /XObject /Subtype /Image /Width 10 /Height 10 /BitsPerComponent 8 \
                    /ColorSpace /DeviceGray /Filter";
    let resources = "/XObject << /X 5 0 R >>";
    let content = "q 100 0 0 100 0 0 cm /X Do Q";
    let refused = |filter: &str, data: &[u8], max_bytes| {
        let image = stream(&format!("{declared} {filter}"), data);
        refused(content, resources, &image, max_bytes)
    };
    for (filter, small, large, huge) in [
        (
            "/JPXDecode",
            jpeg2000(10, 1),
            jpeg2000(2_000, 1),
            jpeg2000(20_000, 1),
        ),
        ("/JBIG2Decode", jbig2(10), jbig2(2_000), jbig2(20_000)),
    ] {
        assert_eq!(refused(filter, &small, 1_000_000), None, "{filter}");
        assert_eq!(
            refused(filter, &large, 1_000_000),
            Some("max_render_bytes"),
            "{filter}"
        );
        // 400 million pixels, past the default.
        assert_eq!(
            refused(filter, &huge, u64::MAX),
            Some("max_image_pixels"),
            "{filter}"
        );
        let chain = format!("[/ASCIIHexDecode {filter}]");
        assert_eq!(
            refused(&chain, &hexed(&huge), u64::MAX),
            Some("max_image_pixels"),
            "{chain}"
        );
    }
    // Behind a predictor, the size of an image is not read: none is drawn.
    let predicted =
        "[/FlateDecode /JBIG2Decode] /DecodeParms [<< /Predictor 12 /Columns 7 >> null]";
    let rows: Vec<u8> = jbig2(2_000)
        .chunks(7)
        .flat_map(|row| [&[0], row].concat())
        .collect();
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    std::io::Write::write_all(&mut encoder, &rows).unwrap();
    assert_eq!(
        refused(predicted, &encoder.finish().unwrap(), 1_000_000),
        Some("max_stream_bytes")
    );
    // Components the colour space does not have are decoded too.
    assert_eq!(refused("/JPXDecode", &jpeg2000(200, 1), 2_000_000), None);
    for components in [100, 300] {
        assert_eq!(
            refused("/JPXDecode", &jpeg2000(200, components), 2_000_000),
            Some("max_render_bytes"),
            "{components}"
        );
    }
}

/// What the interpreter cannot place, a matrix that has no inverse or coordinates past any
/// number, leaves the rest counted.
#[test]
fn what_has_no_place_does_not_stop_the_count() {
    let image = stream(
        "/Type /XObject /Subtype /Image /ColorSpace /DeviceGray /BitsPerComponent 8 \
         /Width 100 /Height 100",
        &[0; 10_000],
    );
    let flat = "/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /Resources << >>";
    let resources = "/XObject << /X 5 0 R >> /Pattern << /Flat 6 0 R /Still 7 0 R >>";
    // Ten times over, past the largest number.
    let scale = format!("{0} {0} -{0} {0} 0 0 cm ", "9".repeat(38)).repeat(10);
    let images = "q 100 0 0 100 0 0 cm /X Do Q ".repeat(10);
    for lost in [
        "/Pattern cs /Flat scn 0 0 100 100 re f".to_owned(),
        "/Pattern cs /Still scn 0 0 100 100 re f".to_owned(),
        format!("q {scale} 1 1 m 9 1 l 5 5 l f Q"),
        format!("q {scale} 1 1 m 9 1 l 5 5 l S Q"),
        format!("q {scale} /X Do Q"),
    ] {
        let content = format!("{lost} {images}");
        let page = format!("/MediaBox [0 0 100 100] /Resources << {resources} >>");
        let cell = |entries: &str| stream(&format!("{flat} /BBox [0 0 9 9] {entries}"), b"");
        let extra = [
            image.clone(),
            cell("/XStep 9 /YStep 9 /Matrix [0 0 0 0 0 0]"),
            cell("/XStep 0 /YStep 0"),
        ];
        let mut limits = Limits::default();
        limits.max_render_bytes = 400_000;
        let data = document(content.as_bytes(), &page, "", &extra);
        let doc = Document::open(data, &OpenOptions::default().limits(limits)).unwrap();
        assert!(
            matches!(
                render_png(&doc, 0, 1.0),
                Err(Error::Pdf(PdfError::LimitExceeded {
                    what: "max_render_bytes"
                }))
            ),
            "{lost}"
        );
    }
}

#[test]
fn each_copy_of_a_patterns_cell_counts_towards_the_cost_of_the_page() {
    let resources = "/Pattern << /X 5 0 R >>";
    let content = "/Pattern cs /X scn 0 0 100 100 re f";
    let bytes = Limits::unbounded().max_render_bytes;
    assert_eq!(refused(content, resources, &pattern(10, 1), bytes), None);
    // 100,000 x 100,000 copies of it overlap at every point.
    assert_eq!(
        refused(content, resources, &pattern(100_000, 1), bytes),
        Some("max_page_cost")
    );
}

/// A page drawing an asymmetric shape: what turns shows.
fn arrow(rotate: u16) -> Document {
    open(document(
        b"1 0 0 rg 50 70 250 100 re f 0 0 1 rg 400 600 100 150 re f",
        &format!("/MediaBox [0 0 600 800] /CropBox [50 70 550 770] /Rotate {rotate}"),
        "",
        &[],
    ))
}

fn raster(doc: &Document, turns: i32) -> sealwax_raster::Raster {
    render(
        doc,
        0,
        &RenderOptions::new(0.5).quarter_turns(turns),
        &|| false,
    )
    .unwrap()
    .unwrap()
}

#[test]
fn pixels_come_as_opaque_rgba_and_the_png_says_the_same() {
    let doc = arrow(0);
    let image = raster(&doc, 0);
    assert_eq!((image.width, image.height), (250, 350));
    assert_eq!(image.pixels.len(), 250 * 350 * 4);
    assert!(image.pixels.chunks(4).all(|p| p[3] == 255));
    let png = Image::decode(&render_png(&doc, 0, 0.5).unwrap());
    let rgb: Vec<u8> = image
        .pixels
        .chunks(4)
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    assert_eq!(png.rgb, rgb);
}

#[test]
fn quarter_turns_show_the_page_as_its_rotation_would() {
    // Turning by quarter turns gives the very image of the page carrying that rotation.
    for (rotate, turns, same_as) in [
        (0, 1, 90),
        (0, 2, 180),
        (0, -1, 270),
        (90, 1, 180),
        (270, 2, 90),
    ] {
        let turned = raster(&arrow(rotate), turns);
        let rotated = raster(&arrow(same_as), 0);
        assert_eq!(
            (turned.width, turned.height),
            (rotated.width, rotated.height),
            "{rotate} + {turns}"
        );
        assert!(turned.pixels == rotated.pixels, "{rotate} + {turns}");
    }
}

/// A page of shapes, curves, a stroke and text over its crop box, turned `rotate`.
fn drawing(rotate: u16) -> Document {
    open(document(
        b"1 0 0 rg 50 70 250 100 re f 0 0 1 rg 400 600 100 150 re f \
          0 0.5 0 RG 3 w 60 80 m 300 700 400 100 540 760 c S \
          0 g BT /F1 31 Tf 1 0 0 1 90.3 401.7 Tm (Tiles agree) Tj ET",
        &format!(
            "/MediaBox [0 0 600 800] /CropBox [50 70 550 770] /Rotate {rotate} \
             /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >>"
        ),
        "",
        &[],
    ))
}

#[test]
fn a_clipped_part_is_that_part_of_the_whole_page_to_rounding() {
    for rotate in [0, 90, 180, 270] {
        let doc = drawing(rotate);
        let options = RenderOptions::new(1.37);
        let whole = render(&doc, 0, &options, &|| false).unwrap().unwrap();
        let (w, h) = (whole.width, whole.height);
        for (x, y, width, height) in [
            (0, 0, 128, 128),
            (w - 128, h - 128, 128, 128),
            (101, 233, 200, 97),
            (0, 0, w, h),
            (w / 2, 0, 1, h),
        ] {
            let clip = Clip {
                x,
                y,
                width,
                height,
            };
            let part = render(&doc, 0, &options.clip(clip), &|| false)
                .unwrap()
                .unwrap();
            assert_eq!((part.width, part.height), (width, height));
            let mut largest = 0;
            for row in 0..height {
                let start = (((y + row) * w + x) * 4) as usize;
                let expected = &whole.pixels[start..start + (width * 4) as usize];
                let got =
                    &part.pixels[(row * width * 4) as usize..((row + 1) * width * 4) as usize];
                for (a, b) in expected.iter().zip(got) {
                    largest = largest.max(a.abs_diff(*b));
                }
            }
            // Coverage is computed from the coordinates moved by whole pixels: at most a level
            // of rounding apart.
            assert!(largest <= 2, "rotate {rotate}, clip {clip:?}: {largest}");
            if (x, y, width, height) == (0, 0, w, h) {
                assert!(
                    part.pixels == whole.pixels,
                    "the whole page as a clip is the page"
                );
            }
        }
    }
}

#[test]
#[expect(clippy::too_many_lines)]
fn a_clip_is_within_the_page_and_its_own_pixels_are_bounded() {
    let doc = drawing(90);
    let whole = render(&doc, 0, &RenderOptions::new(1.0), &|| false)
        .unwrap()
        .unwrap();
    let (w, h) = (whole.width, whole.height);
    for clip in [
        Clip {
            x: 0,
            y: 0,
            width: 0,
            height: 10,
        },
        Clip {
            x: 0,
            y: 0,
            width: 10,
            height: 0,
        },
        Clip {
            x: w - 9,
            y: 0,
            width: 10,
            height: 10,
        },
        Clip {
            x: 0,
            y: h,
            width: 10,
            height: 1,
        },
        Clip {
            x: u32::MAX,
            y: 0,
            width: 1,
            height: 1,
        },
    ] {
        assert!(
            matches!(
                render(&doc, 0, &RenderOptions::new(1.0).clip(clip), &|| false),
                Err(Error::Pdf(PdfError::InvalidArgument { what: "clip" }))
            ),
            "{clip:?}"
        );
    }
    // At 40 pixels per point the page has 560 million pixels, far past the bound; a tile of it
    // is rendered, and the bound counts the tile's.
    let tile = Clip {
        x: 9_000,
        y: 15_000,
        width: 512,
        height: 512,
    };
    let part = render(&doc, 0, &RenderOptions::new(40.0).clip(tile), &|| false)
        .unwrap()
        .unwrap();
    assert_eq!((part.width, part.height), (512, 512));
    assert!(matches!(
        render(&doc, 0, &RenderOptions::new(40.0), &|| false),
        Err(Error::Pdf(PdfError::LimitExceeded {
            what: "max_render_pixels"
        }))
    ));
    let mut limits = Limits::default();
    limits.max_render_pixels = 512 * 511;
    let bounded = Document::open(
        document(b"", "/MediaBox [0 0 600 800]", "", &[]),
        &OpenOptions::default().limits(limits),
    )
    .unwrap();
    assert!(matches!(
        render(
            &bounded,
            0,
            &RenderOptions::new(1.0).clip(Clip {
                x: 0,
                y: 0,
                width: 512,
                height: 512
            }),
            &|| false
        ),
        Err(Error::Pdf(PdfError::LimitExceeded {
            what: "max_render_pixels"
        }))
    ));
    // A clipped rendering is cancelled as a whole one is.
    assert!(
        render(
            &doc,
            0,
            &RenderOptions::new(1.0).clip(Clip {
                x: 0,
                y: 0,
                width: 64,
                height: 64
            }),
            &|| true
        )
        .unwrap()
        .is_none()
    );
}

#[test]
fn a_cancelled_rendering_stops_without_error_and_draws_nothing() {
    let doc = arrow(0);
    for stop_at in 1..=3 {
        let asked = std::cell::Cell::new(0);
        let cancelled = || {
            asked.set(asked.get() + 1);
            asked.get() >= stop_at
        };
        let rendered = render(&doc, 0, &RenderOptions::new(0.5), &cancelled).unwrap();
        assert!(rendered.is_none(), "stopped at the {stop_at}th question");
    }
    assert!(
        render(&doc, 0, &RenderOptions::new(0.5), &|| false)
            .unwrap()
            .is_some()
    );
}

/// A page of 300 by 200 points with a text field, `name`.
fn form() -> Vec<u8> {
    document(
        b"",
        "/MediaBox [0 0 300 200] /Annots [5 0 R]",
        "/AcroForm << /Fields [5 0 R] /DA (/Helv 0 Tf 0 g) >>",
        &[
            b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /Rect [20 80 280 120] /F 4 >>"
                .to_vec(),
        ],
    )
}

#[test]
fn a_modified_document_is_read_again_once_until_it_changes() {
    let mut doc = open(form());
    assert!(doc.reopened_if_modified().unwrap().is_none());
    let values = HashMap::from([("name".to_owned(), FillValue::Text("Alpha".to_owned()))]);
    fill_fields(&mut doc, &values).unwrap();
    let first = doc.reopened_if_modified().unwrap().unwrap();
    render_png(&doc, 0, 1.0).unwrap();
    let again = doc.reopened_if_modified().unwrap().unwrap();
    assert!(std::sync::Arc::ptr_eq(&first, &again), "read again once");
    let values = HashMap::from([("name".to_owned(), FillValue::Text("Bravo".to_owned()))]);
    fill_fields(&mut doc, &values).unwrap();
    let changed = doc.reopened_if_modified().unwrap().unwrap();
    assert!(
        !std::sync::Arc::ptr_eq(&first, &changed),
        "read again after a change"
    );
}

#[test]
fn a_page_rendered_with_the_cache_kept_is_drawn_as_with_a_new_one() {
    let pixels = |doc: &Document, options: &RenderOptions| {
        render(doc, 0, options, &|| false).unwrap().unwrap().pixels
    };
    let anew = |doc: &Document, options: &RenderOptions| {
        release_cache();
        pixels(doc, options)
    };
    let fill = |doc: &mut Document, name: &str| {
        let values = HashMap::from([("name".to_owned(), FillValue::Text(name.to_owned()))]);
        fill_fields(doc, &values).unwrap();
    };
    let mut doc = open(form());
    fill(&mut doc, "Alpha");
    let clip = Clip {
        x: 40,
        y: 120,
        width: 300,
        height: 200,
    };
    // Each render after the first finds the cache another scale or part left.
    for options in [
        RenderOptions::new(1.0),
        RenderOptions::new(2.0),
        RenderOptions::new(2.0).clip(clip),
        RenderOptions::new(1.0),
    ] {
        let kept = pixels(&doc, &options);
        assert_eq!(kept, anew(&doc, &options));
    }
    // Filled again, the field shows its new value, as the document saved and read again does.
    let options = RenderOptions::new(1.0);
    let alpha = pixels(&doc, &options);
    fill(&mut doc, "Bravo");
    let bravo = pixels(&doc, &options);
    assert_ne!(bravo, alpha);
    let saved = open(doc.save(&SaveOptions::default()).unwrap());
    assert_eq!(bravo, anew(&saved, &options));
    release_cache();
}

#[test]
fn a_field_created_on_a_turned_page_shows_where_it_was_placed_and_reads_upright() {
    for rotate in [0, 90, 180, 270] {
        let mut doc = open(document(
            b"",
            &format!("/MediaBox [0 0 600 800] /Rotate {rotate}"),
            "",
            &[],
        ));
        // Placed on the page as it shows, from its top-left corner.
        let (x1, y1, x2, y2) = (100, 50, 400, 90);
        let rect = [f64::from(x1), f64::from(y1), f64::from(x2), f64::from(y2)];
        add_field(
            &mut doc,
            &NewField::new("name", NewFieldKind::Text, 0, rect),
        )
        .unwrap();
        let values = HashMap::from([("name".to_owned(), FillValue::Text("WWWWWWWW".to_owned()))]);
        fill_fields(&mut doc, &values).unwrap();
        let image = Image::decode(&render_png(&doc, 0, 1.0).unwrap());
        let inside = image.dark(x1, y1, x2, y2);
        assert!(inside > 50, "{rotate}: the field shows where it was placed");
        let all = image.dark(0, 0, image.width, image.height);
        assert_eq!(all, inside, "{rotate}: nothing shows elsewhere");
        // The text runs along the field, upright: its ink is wider than high.
        let (mut left, mut right, mut top, mut bottom) = (u32::MAX, 0, u32::MAX, 0);
        for y in (y1 + 3)..(y2 - 3) {
            for x in (x1 + 3)..(x2 - 3) {
                if image.at(x, y).iter().any(|c| *c < 128) {
                    (left, right, top, bottom) =
                        (left.min(x), right.max(x), top.min(y), bottom.max(y));
                }
            }
        }
        assert!(
            right - left > 3 * (bottom - top),
            "{rotate}: the text reads along the field"
        );
    }
}

#[test]
fn a_photo_turned_by_its_exif_data_shows_upright() {
    // Stored 40 x 20, red on the left, blue on the right; its EXIF orientation turns it a quarter
    // clockwise: red on top, blue at the bottom.
    let photo = include_bytes!("../../sealwax-annots/tests/data/photo-40x20-exif6.jpg");
    let (doc, _) = photos_document(&[photo], Limits::default()).unwrap();
    let image = Image::decode(&render_png(&doc, 0, 0.5).unwrap());
    assert_eq!(
        (image.width, image.height),
        (306, 396),
        "a portrait Letter sheet"
    );
    let (middle, top, bottom) = (
        image.width / 2,
        image.height / 2 - 40,
        image.height / 2 + 40,
    );
    let red = image.at(middle, top);
    let blue = image.at(middle, bottom);
    assert!(red[0] > 200 && red[2] < 60, "{red:?} on top");
    assert!(blue[2] > 200 && blue[0] < 60, "{blue:?} at the bottom");
}

#[test]
#[expect(clippy::too_many_lines)]
fn annotations_made_show_as_drawn_and_stay_when_flattened() {
    // A black bar under the highlight, which must show through it.
    let mut doc = open(document(
        b"0 g 100 400 100 20 re f",
        "/MediaBox [0 0 600 800]",
        "",
        &[],
    ));
    let red = [1.0, 0.0, 0.0];
    let blue = [0.0, 0.0, 1.0];
    let green = [0.0, 0.6, 0.0];
    let made = [
        NewAnnotation::new(
            0,
            AnnotationKind::Square {
                rect: [100.0, 600.0, 200.0, 700.0],
            },
        )
        .color(red)
        .width(4.0),
        NewAnnotation::new(
            0,
            AnnotationKind::Circle {
                rect: [300.0, 600.0, 400.0, 700.0],
            },
        )
        .color(red)
        .fill(Some(blue)),
        NewAnnotation::new(
            0,
            AnnotationKind::Highlight {
                quads: vec![[90.0, 425.0, 210.0, 425.0, 90.0, 395.0, 210.0, 395.0]],
            },
        ),
        NewAnnotation::new(
            0,
            AnnotationKind::Ink {
                strokes: vec![vec![[100.0, 300.0], [200.0, 300.0]], vec![[300.0, 300.0]]],
            },
        )
        .color(green)
        .width(6.0),
        NewAnnotation::new(
            0,
            AnnotationKind::StrikeOut {
                quads: vec![[300.0, 420.0, 400.0, 420.0, 300.0, 400.0, 400.0, 400.0]],
            },
        )
        .color(red),
        NewAnnotation::new(
            0,
            AnnotationKind::Line {
                from: [100.0, 200.0],
                to: [200.0, 200.0],
            },
        )
        .color(blue)
        .width(3.0),
        NewAnnotation::new(
            0,
            AnnotationKind::Polygon {
                points: vec![[300.0, 150.0], [400.0, 150.0], [350.0, 250.0]],
            },
        )
        .fill(Some(green))
        .opacity(0.5),
        NewAnnotation::new(
            0,
            AnnotationKind::FreeText {
                rect: [400.0, 50.0, 580.0, 100.0],
                text: "WWWW".to_owned(),
                size: 20.0,
            },
        )
        .width(0.0),
    ];
    for annotation in &made {
        add_annotation(&mut doc, annotation).unwrap();
    }
    let check = |doc: &Document, when: &str| {
        let image = Image::decode(&render_png(doc, 0, 1.0).unwrap());
        // Image rows go down: y in the image is 800 minus y on the page.
        let at = |x: u32, y: u32| image.at(x, 800 - y);
        let near = |pixel: [u8; 3], expected: [u8; 3]| {
            pixel.iter().zip(expected).all(|(a, b)| a.abs_diff(b) < 40)
        };
        assert!(
            near(at(101, 650), [255, 0, 0]),
            "{when}: the square's border"
        );
        assert!(
            near(at(150, 650), [255, 255, 255]),
            "{when}: an empty square"
        );
        assert!(near(at(350, 650), [0, 0, 255]), "{when}: a filled circle");
        assert!(
            near(at(150, 410), [0, 0, 0]),
            "{when}: the text shows through the highlight"
        );
        assert!(near(at(95, 410), [255, 255, 0]), "{when}: the highlight");
        assert!(near(at(150, 300), [0, 153, 0]), "{when}: an ink stroke");
        assert!(near(at(300, 300), [0, 153, 0]), "{when}: a dot of ink");
        // The strike out is a line 1.4 point wide through the middle: red, blended at its edges.
        let strike = (408..=412)
            .map(|y| at(350, y))
            .min_by_key(|p| p[1])
            .unwrap();
        assert!(
            strike[0] > 200 && strike[1] < 120,
            "{when}: the strike out {strike:?}"
        );
        assert!(near(at(150, 200), [0, 0, 255]), "{when}: the line");
        assert!(
            near(at(350, 180), [128, 204, 128]),
            "{when}: a polygon half opaque"
        );
        assert!(image.dark(405, 700, 575, 750) > 50, "{when}: the free text");
    };
    check(&doc, "made");
    let reopened = open(doc.save(&sealwax_core::SaveOptions::default()).unwrap());
    check(&reopened, "saved");
    let mut flat = reopened;
    flatten(&mut flat).unwrap();
    check(&flat, "flattened");
}

/// The renderer cuts the whole of a dashed line into dashes, on the page or off it, and holds all
/// of them at once: about 300 bytes each.
#[test]
fn the_dashes_of_a_line_count_off_the_page_too() {
    // 200,000 points long, a dash every 2: 100,000 dashes.
    let line = "[1 1] 0 d 0 0 m 200000 0 l S";
    assert_eq!(
        refused(line, "", b"<< >>", 20_000_000),
        Some("max_render_bytes")
    );
    assert_eq!(refused(line, "", b"<< >>", 40_000_000), None);
    // A period too short on the page: the line is drawn whole.
    let whole = "[0.01 0.01] 0 d 0 0 m 200000 0 l S";
    assert_eq!(refused(whole, "", b"<< >>", 20_000_000), None);
    // The outlines of stroked glyphs are cut as well.
    let font = "/Font << /F << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >>";
    let text = "BT 1 Tr [1 1] 0 d /F 20000 Tf 0 0 Td (O) Tj ET";
    assert_eq!(
        refused(text, font, b"<< >>", 5_000_000),
        Some("max_render_bytes")
    );
    assert_eq!(refused(text, font, b"<< >>", 100_000_000), None);
}

/// The renderer never ends cutting a line into dashes of a negative length.
#[test]
fn a_line_dashed_by_a_negative_length_is_refused() {
    let data = document(
        b"[-3 2] 0 d 0 0 m 100 100 l S",
        "/MediaBox [0 0 100 100]",
        "",
        &[],
    );
    assert!(matches!(
        render_png(&open(data), 0, 1.0),
        Err(Error::Pdf(PdfError::Unsupported {
            what: "negative dash length"
        }))
    ));
}
