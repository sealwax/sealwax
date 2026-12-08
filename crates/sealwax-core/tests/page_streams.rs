//! Every stream hayro decodes to draw a page counts, whatever leads to it, its filters and their
//! parameters read as hayro reads them.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::io::Write as _;

use common::pdf;
use sealwax_core::{Document, Error, Limits, OpenOptions};

/// A stream of `bytes` blanks, deflated.
fn blanks(dict: &str, bytes: usize) -> String {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    encoder.write_all(&vec![b' '; bytes]).unwrap();
    let data = encoder.finish().unwrap();
    let hex: String = data.iter().map(|b| format!("{b:02x}")).collect();
    stream(
        &format!("{dict} /Filter [/ASCIIHexDecode /FlateDecode]"),
        &format!("{hex}>"),
    )
}

fn stream(dict: &str, data: &str) -> String {
    format!(
        "<< {dict} /Length {} >>\nstream\n{data}\nendstream",
        data.len()
    )
}

/// What a page with `contents`, object 3 being its page, is refused for when a stream may decode
/// to 200,000 bytes.
fn refused(contents: &str, resources: &str, more: &[(u32, &str)]) -> Option<&'static str> {
    let page = format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] /Contents {contents} \
         /Resources << {resources} >> >>"
    );
    let mut objects = vec![
        (1, "<< /Type /Catalog /Pages 2 0 R >>"),
        (2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        (3, page.as_str()),
    ];
    objects.extend_from_slice(more);
    let mut limits = Limits::default();
    limits.max_stream_bytes = 200_000;
    let options = OpenOptions::default().limits(limits);
    let doc = Document::open(pdf(&objects, false), &options).unwrap();
    match doc.check_page(0) {
        Ok(()) => None,
        Err(Error::LimitExceeded { what }) => Some(what),
        Err(error) => panic!("{error}"),
    }
}

/// What `content` is refused for with object 5, which the other objects lead to, of `bytes`.
fn refused_with(content: &str, bytes: usize) -> Option<&'static str> {
    let image = |entries: &str| {
        let sized = "/Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8";
        stream(&format!("{sized} {entries}"), " ")
    };
    let type0 = |entries: &str| {
        format!(
            "<< /Type /Font /Subtype /Type0 /BaseFont /F {entries} /DescendantFonts [<< /Type \
             /Font /Subtype /CIDFontType2 /BaseFont /F /CIDToGIDMap 13 0 R >>] >>"
        )
    };
    let objects = [
        (4, stream("", content)),
        (
            5,
            blanks("/N 3 /FunctionType 4 /Domain [0 1] /Range [0 1]", bytes),
        ),
        (6, image("/ColorSpace [/ICCBased 5 0 R]")),
        (7, image("/ColorSpace [/Indexed /DeviceRGB 1 5 0 R]")),
        (
            8,
            image("/Filter /JBIG2Decode /DecodeParms << /JBIG2Globals 5 0 R >>"),
        ),
        (9, type0("/Encoding /Identity-H").replace("13 0 R", "5 0 R")),
        (10, type0("/Encoding 11 0 R")),
        (11, stream("/Type /CMap /UseCMap 5 0 R", " ")),
        (12, blanks("/FunctionType 0 /BitsPerSample 1", bytes / 30)),
        (13, stream("", " ")),
    ];
    let program = "/FontDescriptor << /FontFile2 5 0 R >>";
    let simple = "/Type /Font /Subtype /TrueType";
    let resources = format!(
        "/XObject << /Profile 6 0 R /Palette 7 0 R /Symbols 8 0 R >> \
         /ColorSpace << /Tint [/Separation /Spot /DeviceGray 5 0 R] \
         /Samples [/Separation /Spot /DeviceGray 12 0 R] >> \
         /Shading << /Sh << /ShadingType 2 /ColorSpace /DeviceGray /Function 5 0 R >> \
         /Deep << /ShadingType 2 /ColorSpace /DeviceGray /Function << /FunctionType 3 \
         /Functions [<< /FunctionType 2 >> << /FunctionType 3 /Functions [5 0 R] >>] >> >> >> \
         /ExtGState << /Mask << /SMask << /S /Alpha /TR 5 0 R >> >> /Transfer << /TR2 5 0 R >> >> \
         /Font << /Plain << {simple} >> /Second << {simple} {program} >> /Glyphs 9 0 R \
         /Codes 10 0 R /Odd << {simple} {program} /DescendantFonts [<< >>] >> >>"
    );
    let objects: Vec<(u32, &str)> = objects.iter().map(|(n, o)| (*n, o.as_str())).collect();
    refused("4 0 R", &resources, &objects)
}

#[test]
fn every_stream_a_page_decodes_is_bounded() {
    for content in [
        "/Profile Do",
        "/Palette Do",
        "/Symbols Do",
        "/Tint cs",
        // hayro keeps four bytes for each of its bits.
        "/Samples cs",
        "/Sh sh",
        "/Deep sh",
        "/Mask gs",
        "/Transfer gs",
        "/Second 9 Tf",
        // Both are written in the resources, whose number they have.
        "/Plain 9 Tf /Second 9 Tf",
        "/Glyphs 9 Tf",
        "/Codes 9 Tf",
        "/Odd 9 Tf",
        "BI /W 1 /H 1 /CS /Tint ID a EI",
    ] {
        assert_eq!(refused_with(content, 100_000), None, "{content}");
        let refused = refused_with(content, 300_000);
        assert_eq!(refused, Some("max_stream_bytes"), "{content}");
    }
}

/// The streams of a content are joined: one named four times counts four times, for what it holds
/// when that is more than what it decodes to.
#[test]
fn the_streams_of_a_content_count_together() {
    let decodes = blanks("", 60_000);
    let holds = stream(
        "/Filter /ASCIIHexDecode",
        &format!(">{}", "x".repeat(60_000)),
    );
    for part in [&decodes, &holds] {
        for (times, expected) in [(3, None), (4, Some("max_stream_bytes"))] {
            let contents = format!("[{}]", "4 0 R ".repeat(times));
            assert_eq!(refused(&contents, "", &[(4, part)]), expected, "{times}");
        }
    }
}

/// Each array is read once: these lead to 2⁴⁰.
#[test]
fn arrays_that_share_arrays_take_no_time() {
    let arrays: Vec<String> = (11..51)
        .map(|next| format!("[{next} 0 R {next} 0 R]"))
        .collect();
    let mut objects: Vec<(u32, &str)> = (10..).zip(arrays.iter().map(String::as_str)).collect();
    let content = stream("", "/Space cs");
    objects.extend([(4, content.as_str()), (50, "[/DeviceGray]")]);
    objects.dedup_by_key(|(number, _)| *number);
    let resources = "/ColorSpace << /Space 10 0 R >>";
    assert_eq!(refused("4 0 R", resources, &objects), None);
}
