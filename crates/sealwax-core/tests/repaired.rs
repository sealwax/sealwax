//! hayro reads a file whose cross-reference is wrong from start to end, and decodes the object
//! streams it finds there. Only then do those count: a file whose cross-reference is right may hold
//! others, or what looks like it, in what is attached to it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Write as _;

use sealwax_core::{Document, Error, Limits, OpenOptions};

/// An object stream of 4 MB that nothing names.
fn unused() -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    let mut data = b"98 0 null".to_vec();
    data.resize(4 << 20, b' ');
    encoder.write_all(&data).unwrap();
    let packed = encoder.finish().unwrap();
    let dict = "/Type /ObjStm /N 1 /First 5 /Filter /FlateDecode";
    let mut object = format!("99 0 obj\n<< {dict} /Length {} >>\nstream\n", packed.len());
    object.push_str("DATA\nendstream\nendobj\n");
    let at = object.find("DATA").unwrap();
    let mut object = object.into_bytes();
    object.splice(at..at + 4, packed);
    object
}

/// A document with its catalog, page tree and page in object 4, after `first`. `change` replaces
/// a part of it by another as long.
fn document(first: &[u8], change: Option<(&str, &str)>) -> Vec<u8> {
    let members = "1 00 2 34 3 76 << /Type /Catalog /Pages 2 0 R >> \
                   << /Type /Pages /Kids [3 0 R] /Count 1 >> \
                   << /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] >>";
    let mut data = b"%PDF-1.7\n".to_vec();
    data.extend(first);
    let start = data.len();
    let mut rest = format!(
        "4 0 obj\n<< /Type /ObjStm /N 3 /First 15 /Length {} >>\nstream\n{members}\n\
         endstream\nendobj\n",
        members.len()
    );
    let second = start + rest.len();
    rest += "5 0 obj\n[1 2]\nendobj\n";
    let section = start + rest.len();
    let rows = format!(
        "02 00000004 00 02 00000004 01 02 00000004 02 \
         01 {start:08x} 00 01 {second:08x} 00 01 {section:08x} 00>"
    );
    rest += &format!(
        "6 0 obj\n<< /Type /XRef /Size 7 /Index [1 6] /W [1 4 1] /Root 1 0 R /Unused 1 \
         /Filter /ASCIIHexDecode /Length {} >>\nstream\n{rows}\nendstream\nendobj\n\
         startxref\n{section}\n%%EOF\n",
        rows.len()
    );
    if let Some((from, to)) = change {
        assert_eq!(from.len(), to.len(), "{from}");
        assert_eq!(rest.matches(from).count(), 1, "{from}");
        rest = rest.replace(from, to);
    }
    data.extend(rest.bytes());
    data
}

/// As [`document`], the length of the object stream, `more` after its first `endstream`, being in
/// another object.
fn with_length_elsewhere(more: &str) -> Vec<u8> {
    let mut data = b"%PDF-1.7\n".to_vec();
    data.extend(unused());
    let members = "1 0 2 34 3 76 << /Type /Catalog /Pages 2 0 R >> \
                   << /Type /Pages /Kids [3 0 R] /Count 1 >> \
                   << /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] >>";
    let digits: String = members.bytes().map(|byte| format!("{byte:02x}")).collect();
    let digits = format!("{digits}{more}");
    let mut rows = String::from("02 00000004 00 02 00000004 01 02 00000004 02 ");
    for object in [
        format!(
            "4 0 obj\n<< /N 3 /First 14 /Filter /ASCIIHexDecode /Length 5 0 R >>\nstream\n\
             {digits}\nendstream\nendobj\n"
        ),
        format!("5 0 obj\n{}\nendobj\n", digits.len()),
    ] {
        rows += &format!("01 {:08x} 00 ", data.len());
        data.extend(object.bytes());
    }
    let section = data.len();
    rows += &format!("01 {section:08x} 00>");
    data.extend(
        format!(
            "6 0 obj\n<< /Type /XRef /Size 7 /Index [1 6] /W [1 4 1] /Root 1 0 R \
             /Filter /ASCIIHexDecode /Length {} >>\nstream\n{rows}\nendstream\nendobj\n\
             startxref\n{section}\n%%EOF\n",
            rows.len()
        )
        .bytes(),
    );
    data
}

/// hayro knows the length of an object stream that another object gives: what it decodes, or that
/// it cannot, may depend on what follows the first `endstream`.
#[test]
fn an_object_stream_is_read_as_far_as_another_object_says() {
    assert_eq!(refused(with_length_elsewhere("")), None);
    assert_eq!(refused(with_length_elsewhere(" \n")), None);
    let refusal = Some("max_stream_bytes");
    assert_eq!(refused(with_length_elsewhere("\nendstream zz")), refusal);
}

/// What the document in `data` is refused for with at most a megabyte to decode.
fn refused(data: Vec<u8>) -> Option<&'static str> {
    let mut limits = Limits::default();
    limits.max_stream_bytes = 1 << 20;
    match Document::open(data, &OpenOptions::default().limits(limits)) {
        Ok(doc) => {
            assert_eq!(doc.page_count(), 1);
            None
        }
        Err(Error::LimitExceeded { what }) => Some(what),
        Err(error) => panic!("{error}"),
    }
}

#[test]
fn object_streams_nothing_names_count_only_when_the_file_is_repaired() {
    let first = unused();
    assert_eq!(refused(document(&first, None)), None);
    for change in [
        // An object that is not there, and one without an end.
        ("5 0 obj", "7 0 obj"),
        ("5 0 obj", "5 . obj"),
        ("[1 2]", "[1 2 "),
        // Another object at the place of the page, and none.
        ("3 76 ", "9 76 "),
        ("04 02 ", "04 09 "),
        // A catalog that ends where the next object starts, or cannot be used.
        ("2 34 ", "2 20 "),
        ("/Pages 2 0 R", "/Pages 2    "),
        ("/Root 1 0 R", "/Root 5 0 R"),
        ("/Root 1 0 R", "/Root 8 0 R"),
        // Rows, widths and sections that cannot be read.
        ("02 00000004 01", "03 00000004 01"),
        ("/W [1 4 1]", "/W [1 0 1]"),
        ("/Unused 1", "/Prev   9"),
        // An object stream that is not named.
        ("02 00000004 00", "02 00000008 00"),
    ] {
        let data = document(&first, Some(change));
        assert_eq!(refused(data), Some("max_stream_bytes"), "{change:?}");
    }
}

/// A file attached to a document may have any text in it, and any other document.
#[test]
fn what_would_take_long_to_repair_opens_when_there_is_nothing_to() {
    for (text, expected) in [
        ("5 0 obj [\n", Some("objects in objects")),
        ("trailer\n<< /Root 1 0 R >>\n", Some("trailers")),
    ] {
        let mut data = text.repeat(50_000);
        if expected == Some("trailers") {
            data += &format!(
                "1 0 obj\n<< /Type /Catalog /Pages 2 0 R /Pad ({}) >>\nendobj\n",
                "x".repeat(1 << 20)
            );
        }
        let first = format!(
            "7 0 obj\n<< /Length {} >>\nstream\n{data}\nendstream\nendobj\n",
            data.len()
        );
        assert_eq!(refused(document(first.as_bytes(), None)), None, "{text}");
        let damaged = document(first.as_bytes(), Some(("[1 2]", "[1 2 ")));
        assert_eq!(refused(damaged), expected, "{text}");
    }
}

/// hayro reads the trailer of a table right after its last part, and nothing else.
#[test]
fn a_table_that_cannot_be_read_makes_hayro_repair_the_file() {
    for (after, expected) in [("", None), ("6 \n", Some("max_stream_bytes"))] {
        let mut data = b"%PDF-1.7\n".to_vec();
        data.extend(unused());
        let mut entries = String::new();
        for object in [
            "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
            "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n",
            "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] >>\nendobj\n",
        ] {
            entries += &format!("{:010} 00000 n \n", data.len());
            data.extend(object.bytes());
        }
        let start = data.len();
        data.extend(
            format!(
                "xref\n1 3\n{entries}{after}trailer\n<< /Size 4 /Root 1 0 R >>\n\
                 startxref\n{start}\n%%EOF\n"
            )
            .bytes(),
        );
        assert_eq!(refused(data), expected, "{after:?}");
    }
}
