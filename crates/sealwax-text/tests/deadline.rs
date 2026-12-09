//! The deadline is looked at while a page is read: hayro may spend seconds on one that the other
//! bounds allow.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::{Duration, Instant};

use sealwax_core::{Document, Error, Limits, OpenOptions, Result};
use sealwax_text::{drawings, drawn, extract_image, glyphs, images, text_census, words};

/// A page of one form, which draws another ten times, and so on, six deep: a million in all.
fn nested_forms(deadline: Duration) -> Document {
    let mut data = "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
                    2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
                    3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 99 99] /Contents 4 0 R \
                    /Resources << /XObject << /F 5 0 R >> >> >> endobj\n\
                    4 0 obj << /Length 5 >> stream\n/F Do\nendstream endobj\n"
        .to_owned();
    let form = "/Type /XObject /Subtype /Form /BBox [0 0 9 9]";
    for number in 5..11 {
        let content = "/F Do ".repeat(10);
        data += &format!(
            "{number} 0 obj << {form} /Resources << /XObject << /F {} 0 R >> >> /Length {} >> \
             stream\n{content}\nendstream endobj\n",
            number + 1,
            content.len()
        );
    }
    data += &format!("11 0 obj << {form} /Length 1 >> stream\nn\nendstream endobj\n");
    data += "trailer << /Root 1 0 R >>\n";
    let limits = Limits::default().timeout(deadline);
    let options = OpenOptions::default().limits(limits);
    Document::open(data.into_bytes(), &options).unwrap()
}

fn assert_stopped<T>(what: &str, read: impl Fn(&Document) -> Result<T>) {
    let doc = nested_forms(Duration::from_millis(200));
    let start = Instant::now();
    match read(&doc) {
        Err(Error::Timeout) => {}
        Err(other) => panic!("{what}: {other:?}"),
        Ok(_) => panic!("{what}: read in {:?}", start.elapsed()),
    }
    let took = start.elapsed();
    assert!(took < Duration::from_secs(1), "{what}: {took:?}");
}

#[test]
fn reading_a_page_stops_at_the_deadline() {
    assert_stopped("glyphs", |doc| glyphs(doc, 0, true));
    assert_stopped("words", |doc| words(doc, 0, true));
    assert_stopped("drawings", |doc| drawings(doc, 0, true));
    assert_stopped("images", |doc| images(doc, 0));
    assert_stopped("an image", |doc| extract_image(doc, 0, 0));
    assert_stopped("census", text_census);
    assert_stopped("drawn", |doc| drawn(doc, 0, b"/F Do", b"Unit", 1));
}

/// What was stopped is read whole with more time, by the same thread.
#[test]
fn a_document_is_read_after_another_was_stopped() {
    assert_stopped("glyphs", |doc| glyphs(doc, 0, false));
    let data = "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
                2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
                3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 99 99] /Contents 4 0 R \
                /Resources << /Font << /F << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> \
                >> >> >> endobj\n\
                4 0 obj << /Length 24 >> stream\nBT /F 9 Tf (text) Tj ET \nendstream endobj\n\
                trailer << /Root 1 0 R >>\n";
    let doc = Document::open(data.as_bytes().to_vec(), &OpenOptions::default()).unwrap();
    assert_eq!(glyphs(&doc, 0, false).unwrap().len(), 4);
}
