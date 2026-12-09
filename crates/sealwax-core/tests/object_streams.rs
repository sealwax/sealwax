//! What hayro decodes to open a document is bounded before it does, however the file leads to it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Write as _;
use std::time::{Duration, Instant};

use sealwax_core::{Document, Error, Limits, OpenOptions};

fn deflate(data: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

/// The numbers and places of the catalog, the page tree and a page, then the three, then blanks.
fn members(padding: usize) -> (String, Vec<u8>) {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >> ",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >> ",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] >> ",
    ];
    let (mut header, mut body) = (String::new(), String::new());
    for (number, object) in (1..).zip(objects) {
        header += &format!("{number} {} ", body.len());
        body += object;
    }
    let mut data = format!("{header}{body}").into_bytes();
    data.resize(data.len() + padding, b' ');
    (header, data)
}

/// A file being written, with where its objects start.
struct File {
    data: Vec<u8>,
    starts: Vec<usize>,
}

impl File {
    fn new() -> Self {
        Self {
            data: b"%PDF-1.7\n".to_vec(),
            starts: Vec::new(),
        }
    }

    fn stream(&mut self, dict: &str, data: &[u8]) {
        self.data
            .extend(format!("<< {dict} /Length {} >>\nstream\n", data.len()).bytes());
        self.data.extend(data);
        self.data.extend(b"\nendstream\nendobj\n");
    }

    /// Object 4 and on.
    fn object(&mut self) -> usize {
        let number = 4 + self.starts.len();
        self.starts.push(self.data.len());
        self.data.extend(format!("{number} 0 obj\n").bytes());
        number
    }

    /// End with a cross-reference stream that puts objects 1 to 3 in object 4.
    fn end(self) -> Vec<u8> {
        self.end_after("", &[])
    }

    /// As [`File::end`], the cross-reference starting with the `ranges` of its `rows`.
    fn end_after(mut self, ranges: &str, rows: &[[u8; 6]]) -> Vec<u8> {
        let number = self.object();
        let mut rows = rows.concat();
        rows.extend([0; 6]);
        for index in 0..3 {
            rows.extend([2, 0, 0, 0, 4, index]);
        }
        for start in &self.starts {
            rows.push(1);
            rows.extend(u32::try_from(*start).unwrap().to_be_bytes());
            rows.push(0);
        }
        let size = number + 1;
        let entries = format!(
            "/Type /XRef /Size {size} /W [1 4 1] /Index [{ranges} 0 {size}] /Root 1 0 R \
             /Filter /FlateDecode"
        );
        self.stream(&entries, &deflate(&rows));
        let start = *self.starts.last().unwrap();
        self.data
            .extend(format!("startxref\n{start}\n%%EOF\n").bytes());
        self.data
    }

    /// End with trailers and no cross-reference, which hayro then makes itself.
    fn end_damaged(mut self, trailers: usize) -> Vec<u8> {
        self.data
            .extend("trailer\n<< /Root 1 0 R >>\n".repeat(trailers).bytes());
        self.data
    }
}

/// What the document in `data` is refused for with at most a megabyte to decode. One that opens
/// has its page, which is in the object stream.
fn refused(data: Vec<u8>, limits: Limits) -> Option<&'static str> {
    match Document::open(data, &OpenOptions::default().limits(limits)) {
        Ok(doc) => {
            assert_eq!(doc.page_count(), 1);
            None
        }
        Err(Error::LimitExceeded { what }) => Some(what),
        Err(error) => panic!("{error}"),
    }
}

fn a_megabyte() -> Limits {
    let mut limits = Limits::default();
    limits.max_stream_bytes = 1 << 20;
    limits
}

#[test]
fn an_object_stream_counts_whatever_its_dictionary_says() {
    let long = format!(
        "/Type /ObjStm /Filter /FlateDecode /Pad ({})",
        "x".repeat(5_000)
    );
    for dict in [
        "/Type /ObjStm /Filter /FlateDecode",
        "/Type /ObjStm /F /FlateDecode",
        "/Type /Obj#53tm /Filter /Fl",
        "/Type /#4fbjSt#6D /Filter [/FlateDecode]",
        "/#54ype /ObjStm /Filter /FlateDecode",
        &long,
        // The cross-reference is enough for hayro.
        "/Filter /FlateDecode",
        "/Type /XObject /Filter /FlateDecode",
    ] {
        for (padding, expected) in [(1_000, None), (4 << 20, Some("max_stream_bytes"))] {
            let file = || {
                let (header, data) = members(padding);
                let mut file = File::new();
                file.object();
                file.stream(
                    &format!("{dict} /N 3 /First {}", header.len()),
                    &deflate(&data),
                );
                file
            };
            let start: String = dict.chars().take(60).collect();
            assert_eq!(refused(file().end(), a_megabyte()), expected, "{start}");
            if dict.contains("ype /") && !dict.contains("XObject") {
                let data = file().end_damaged(1);
                assert_eq!(refused(data, a_megabyte()), expected, "damaged: {start}");
            }
        }
    }
}

/// Filters another object gives cannot be read before the document is.
#[test]
fn an_object_stream_with_filters_elsewhere_is_refused() {
    let (header, data) = members(4 << 20);
    let mut file = File::new();
    file.object();
    let dict = format!("/Type /ObjStm /Filter 5 0 R /N 3 /First {}", header.len());
    file.stream(&dict, &deflate(&data));
    file.object();
    file.data.extend(b"/FlateDecode\nendobj\n");
    assert_eq!(refused(file.end(), a_megabyte()), Some("max_stream_bytes"));
}

/// A length another object gives may say more than the first `endstream`.
#[test]
fn an_object_stream_counts_past_a_false_end() {
    for (padding, expected) in [(1_000, None), (4 << 20, Some("max_stream_bytes"))] {
        let (header, mut data) = members(0);
        data.extend(b"\nendstream\n");
        // Those as they are, then blanks.
        let length = u16::try_from(data.len()).unwrap();
        let mut packed = vec![0x78, 0x01, 0];
        packed.extend(length.to_le_bytes());
        packed.extend((!length).to_le_bytes());
        packed.extend(data);
        packed.extend(deflate(&vec![b' '; padding]).split_off(2));
        let mut file = File::new();
        file.object();
        let entries = format!("/N 3 /First {} /Filter /FlateDecode", header.len());
        file.data
            .extend(format!("<< {entries} /Length 5 0 R >>\nstream\n").bytes());
        file.data.extend(&packed);
        file.data.extend(b"\nendstream\nendobj\n");
        file.object();
        file.data
            .extend(format!("{}\nendobj\n", packed.len()).bytes());
        assert_eq!(refused(file.end(), a_megabyte()), expected, "{padding}");
    }
}

/// In a damaged file, hayro looks for what an object stream holds in the last object it read,
/// even when the stream is not part of it.
#[test]
fn the_object_hayro_takes_for_an_object_stream_counts() {
    for (padding, expected) in [(1_000, None), (4 << 20, Some("max_stream_bytes"))] {
        let (header, data) = members(padding);
        let mut file = File::new();
        file.object();
        let dict = format!("/Filter /FlateDecode /N 3 /First {}", header.len());
        file.stream(&dict, &deflate(&data));
        let dict = format!("/Type /ObjStm /N 3 /First {}", header.len());
        // As many objects at the same places, none of them of use.
        let (_, mut useless) = members(0);
        useless[header.len()..].fill(b'0');
        file.stream(&dict, &useless);
        assert_eq!(refused(file.end_damaged(1), a_megabyte()), expected);
    }
}

/// hayro decodes the object stream with the catalog again for each trailer of a damaged file.
#[test]
fn trailers_count_for_what_each_makes_hayro_decode() {
    for (trailers, expected) in [(10, None), (5_000, Some("trailers"))] {
        let (header, data) = members(1 << 20);
        let mut file = File::new();
        file.object();
        let dict = format!(
            "/Type /ObjStm /Filter /FlateDecode /N 3 /First {}",
            header.len()
        );
        file.stream(&dict, &deflate(&data));
        assert_eq!(
            refused(file.end_damaged(trailers), Limits::default()),
            expected
        );
    }
}

/// The last object stream with the catalog is the one hayro decodes: a file that holds others as
/// they are, as a portfolio does, was refused for the largest of all.
#[test]
fn trailers_count_for_the_last_object_stream_with_their_catalog() {
    let typed = "/Type /ObjStm /Filter /FlateDecode";
    for (paddings, expected) in [
        ([1 << 20, 100], None),
        ([100, 1 << 20], Some("trailers")),
        ([1 << 20, 1 << 20], Some("trailers")),
    ] {
        let mut file = File::new();
        for padding in paddings {
            file.object();
            container(&mut file, typed, padding);
        }
        assert_eq!(
            refused(file.end_damaged(5_000), Limits::default()),
            expected,
            "{paddings:?}"
        );
    }
    // One whose members have no place holds none.
    let mut file = File::new();
    file.object();
    container(&mut file, typed, 1 << 20);
    file.object();
    file.stream("/Type /ObjStm /N 1 /First 6", b"1 99  null");
    assert_eq!(
        refused(file.end_damaged(5_000), Limits::default()),
        Some("trailers")
    );
}

/// A catalog that is an object of its own is read again for each trailer too.
#[test]
fn trailers_count_for_a_long_catalog() {
    for (trailers, expected) in [(10, None), (5_000, Some("trailers"))] {
        let mut data = b"%PDF-1.7\n".to_vec();
        for (number, object) in [
            (2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned()),
            (
                3,
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] >>".to_owned(),
            ),
            (
                1,
                format!(
                    "<< /Type /Catalog /Pages 2 0 R /Pad ({}) >>",
                    "x".repeat(1 << 20)
                ),
            ),
        ] {
            data.extend(format!("{number} 0 obj\n{object}\nendobj\n").bytes());
        }
        data.extend("trailer\n<< /Root 1 0 R >>\n".repeat(trailers).bytes());
        assert_eq!(refused(data, Limits::default()), expected);
    }
}

/// hayro keeps an object stream it can read, and decodes another again for each object.
#[test]
fn a_large_object_stream_that_cannot_be_read_is_refused() {
    for (filter, bytes, expected) in [
        (
            "[/FlateDecode /Crypt]",
            4 << 20,
            Some("object streams that cannot be read"),
        ),
        ("[/FlateDecode /Crypt]", 1_000, None),
        ("[/FlateDecode]", 4 << 20, None),
    ] {
        let mut file = File::new();
        file.object();
        container(&mut file, "/Type /ObjStm /Filter /FlateDecode", 0);
        file.object();
        let dict = format!("/Type /ObjStm /N 1 /First 4 /Filter {filter}");
        file.stream(&dict, &deflate(&vec![b' '; bytes]));
        // Object 9 is the first one of object 5.
        let data = file.end_after("9 1", &[[2, 0, 0, 0, 5, 0]]);
        assert_eq!(
            refused(data, Limits::default()),
            expected,
            "{filter} {bytes}"
        );
    }
}

/// The parameters of `FlateDecode` may be anywhere: they add nothing to what it decodes to.
#[test]
fn an_object_stream_with_parameters_elsewhere_opens() {
    for (parameters, padding, expected) in [
        ("/DecodeParms 5 0 R", 1_000, None),
        ("/DecodeParms 5 0 R", 4 << 20, Some("max_stream_bytes")),
        ("/DP 5 0 R", 1_000, None),
    ] {
        let mut file = File::new();
        file.object();
        container(
            &mut file,
            &format!("/Type /ObjStm /Filter /FlateDecode {parameters}"),
            padding,
        );
        file.object();
        file.data.extend(b"<< /Predictor 1 >>\nendobj\n");
        assert_eq!(refused(file.end(), a_megabyte()), expected, "{parameters}");
    }
}

/// Without any object stream either, a damaged file is read from start to end.
#[test]
fn objects_one_in_another_are_refused_in_any_file() {
    let mut data = b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_vec();
    data.extend("5 0 obj [\n".repeat(50_000).bytes());
    assert_eq!(refused(data, Limits::default()), Some("objects in objects"));
}

/// 100 KB took 5 GB: hayro keeps where each object is, and a byte is enough to name one.
#[test]
fn a_cross_reference_naming_too_many_objects_is_refused() {
    let count = 9_000_000;
    let mut file = File::new();
    file.object();
    let dict = format!("/Type /XRef /Size {count} /W [0 1 0] /Root 1 0 R /Filter /FlateDecode");
    file.stream(&dict, &deflate(&vec![9; count]));
    let start = file.starts[0];
    file.data
        .extend(format!("startxref\n{start}\n%%EOF\n").bytes());
    assert_eq!(
        refused(file.data, Limits::default()),
        Some("cross-reference entries")
    );
}

/// An object stream of `padding` bytes and more with the document, `dict` in its dictionary.
fn container(file: &mut File, dict: &str, padding: usize) {
    let (header, data) = members(padding);
    let dict = format!("{dict} /N 3 /First {}", header.len());
    file.stream(&dict, &deflate(&data));
}

/// A number past the last one ends the ranges for a reader that adds to it, not for hayro.
#[test]
fn ranges_up_to_the_last_number_are_followed() {
    for (padding, expected) in [(1_000, None), (4 << 20, Some("max_stream_bytes"))] {
        let mut file = File::new();
        file.object();
        container(&mut file, "/Filter /FlateDecode", padding);
        let data = file.end_after("4294967295 1", &[[0; 6]]);
        assert_eq!(refused(data, a_megabyte()), expected, "{padding}");
    }
}

/// hayro reads the short name of the filters first, which another object may give here.
#[test]
fn filters_elsewhere_are_refused_behind_those_of_an_image() {
    let mut file = File::new();
    file.object();
    container(&mut file, "/F 5 0 R /Filter [/DCTDecode]", 4 << 20);
    file.object();
    file.data.extend(b"/FlateDecode\nendobj\n");
    assert_eq!(refused(file.end(), a_megabyte()), Some("max_stream_bytes"));
}

/// Object 4 starts in a comment of object 5: both have the data of one stream, each its filters.
#[test]
fn objects_that_share_their_data_count_each() {
    for (padding, expected) in [(1_000, None), (4 << 20, Some("max_stream_bytes"))] {
        let (header, data) = members(padding);
        let packed = deflate(&data);
        let mut file = File::new();
        let around = file.data.len();
        file.data.extend(b"5 0 obj\n<< /F /AHx %");
        file.starts = vec![file.data.len(), around];
        let entries = format!("/N 3 /First {} /Filter /FlateDecode", header.len());
        let length = packed.len();
        file.data
            .extend(format!("4 0 obj <<\n{entries} /Length {length} >>\nstream\n").bytes());
        file.data.extend(&packed);
        file.data.extend(b"\nendstream\nendobj\n");
        // The one around is named first, and has object 9.
        let [a, b, c, d] = u32::try_from(around).unwrap().to_be_bytes();
        let data = file.end_after("5 1 9 1", &[[1, a, b, c, d, 0], [2, 0, 0, 0, 5, 0]]);
        assert_eq!(refused(data, a_megabyte()), expected, "{padding}");
    }
}

/// Plain objects, and as object 4 a cross-reference stream of `bytes`, that no table names.
fn with_unused_section(bytes: usize) -> (Vec<u8>, usize) {
    let mut data = b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
        2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n\
        3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] >>\nendobj\n"
        .to_vec();
    let section = data.len();
    let packed = deflate(&vec![0; bytes]);
    let dict = "/Type /XRef /Size 5 /W [1 1 1] /Filter /FlateDecode";
    data.extend(format!("4 0 obj\n<< {dict} /Length {} >>\nstream\n", packed.len()).bytes());
    data.extend(packed);
    data.extend(b"\nendstream\nendobj\n");
    (data, section)
}

/// hayro reads the sections a trailer names before the entries of its own table, whatever those
/// are, and gives up past 256 sections only once it has read as many.
#[test]
fn sections_count_in_the_order_they_are_read() {
    for (bytes, expected) in [(3_000, None), (4 << 20, Some("max_stream_bytes"))] {
        let (mut data, section) = with_unused_section(bytes);
        let start = data.len();
        data.extend(b"xref\n4294967295 1\n0000000009 00000 n \ntrailer\n");
        data.extend(
            format!("<< /Root 1 0 R /Prev {section} >>\nstartxref\n{start}\n%%EOF\n").bytes(),
        );
        assert_eq!(refused(data, a_megabyte()), expected, "numbers: {bytes}");

        let (mut data, section) = with_unused_section(bytes);
        let mut previous = String::new();
        for _ in 0..300 {
            let start = data.len();
            data.extend(format!("xref\n0 0\ntrailer\n<< /Root 1 0 R {previous} >>\n").bytes());
            previous = format!("/Prev {start}");
        }
        let start = data.len();
        let other = previous.replace("Prev", "XRefStm");
        data.extend(
            format!(
                "xref\n0 0\ntrailer\n<< /Root 1 0 R /Prev {section} {other} >>\n\
                 startxref\n{start}\n%%EOF\n"
            )
            .bytes(),
        );
        assert_eq!(refused(data, a_megabyte()), expected, "sections: {bytes}");
    }
}

/// hayro reads the file from start to end to find an object that is not where it is said to be,
/// and decodes it to know that it has not what it should: 5 KB took 4 GB.
#[test]
fn an_object_stream_counts_where_it_is_found_again() {
    // The blank before object 7, then object 7.
    for said in [8, 9] {
        let mut file = File::new();
        file.data.extend(b"7 0 obj\nnull\nendobj\n");
        file.object();
        container(&mut file, "/Filter /FlateDecode", 4 << 20);
        file.starts = vec![said];
        let refused = refused(file.end(), a_megabyte());
        assert_eq!(refused, Some("max_stream_bytes"), "{said}");
    }
}

/// The rest of the file is not part of a stream whose length is in another object.
#[test]
fn an_object_stream_is_no_longer_than_the_length_another_object_gives() {
    let mut file = File::new();
    file.object();
    let (header, data) = members(0);
    let dict = format!("/Type /ObjStm /N 3 /First {}", header.len());
    file.data
        .extend(format!("<< {dict} /Length 5 0 R >>\nstream\n").bytes());
    file.data.extend(&data);
    file.data.extend(b"\nendstream\nendobj\n");
    file.object();
    file.data
        .extend(format!("{}\nendobj\n", data.len()).bytes());
    file.object();
    file.stream("", &vec![b'x'; 4 << 20]);
    assert_eq!(refused(file.end(), a_megabyte()), None);
}

/// hayro keeps where each object of an object stream is, and four bytes are enough to name one.
#[test]
fn object_streams_naming_too_many_objects_are_refused() {
    let count = 9_000_000;
    let mut file = File::new();
    file.object();
    let dict = format!(
        "/Type /ObjStm /Filter /FlateDecode /N {count} /First {}",
        count * 4
    );
    file.stream(&dict, &deflate(&b"1 0 ".repeat(count)));
    assert_eq!(
        refused(file.end(), Limits::default()),
        Some("objects in object streams")
    );
}

/// The end of this one is far from its start, and each entry leads to it.
#[test]
fn an_object_many_entries_name_is_read_once() {
    let mut file = File::new();
    file.object();
    container(&mut file, "/Filter /FlateDecode", 0);
    let start = u32::try_from(file.data.len()).unwrap().to_be_bytes();
    file.object();
    let filling = "x".repeat(1 << 20);
    file.data
        .extend(format!("<< /Length 1 >>\nstream\n{filling}\nendstream\nendobj\n").bytes());
    let times = 100_000;
    let [a, b, c, d] = start;
    let mut rows = vec![[1, a, b, c, d, 0]; times];
    rows.push([2, 0, 0, 0, 5, 0]);
    let data = file.end_after(&format!("{}9 1", "5 1 ".repeat(times)), &rows);
    assert_eq!(refused(data, Limits::default()), None);
}

/// The data of an image has the start of many objects: hayro gives up on these at once.
#[test]
fn data_that_look_like_objects_take_no_time() {
    let mut file = File::new();
    file.object();
    container(&mut file, "/Type /ObjStm /Filter /FlateDecode", 0);
    file.object();
    file.stream(
        "",
        &b"<<[no <<<no <</A[[/B no << /A [1 (b) no ".repeat(100_000),
    );
    assert_eq!(refused(file.end(), Limits::default()), None);
}

/// Each dictionary is read to the end of the file, which the string in it lacks: the square of
/// its size.
#[test]
fn dictionaries_without_an_end_are_not_read_past_the_deadline() {
    let mut data = b"%PDF-1.7\n%/ObjStm\n".to_vec();
    data.extend(b"<<( ".repeat(500_000));
    let mut limits = Limits::default();
    let start = Instant::now();
    limits.deadline = Some(start + Duration::from_millis(100));
    let opened = Document::open(data, &OpenOptions::default().limits(limits));
    assert!(matches!(opened, Err(Error::Timeout)), "{opened:?}");
    assert!(start.elapsed() < Duration::from_secs(10));
}
