//! What hayro decodes to open a document is bounded before it does, however the file leads to it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Write as _;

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
    fn end(mut self) -> Vec<u8> {
        let number = self.object();
        let mut rows = vec![0; 6];
        for index in 0..3 {
            rows.extend([2, 0, 0, 0, 4, index]);
        }
        for start in &self.starts {
            rows.push(1);
            rows.extend(u32::try_from(*start).unwrap().to_be_bytes());
            rows.push(0);
        }
        let entries = format!("/Type /XRef /Size {} /W [1 4 1] /Root 1 0 R", number + 1);
        self.stream(&entries, &rows);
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
