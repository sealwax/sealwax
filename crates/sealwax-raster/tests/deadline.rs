//! The deadline is looked at before a page is drawn and while what it takes is read: the renderer
//! itself cannot be stopped.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::{Duration, Instant};

use sealwax_core::{Document, Error as PdfError, Limits, OpenOptions};
use sealwax_raster::{Error, grayscale, render_png};

const DEADLINE: Duration = Duration::from_millis(300);

/// A page that draws `content`, object 5 and on being `more`.
fn document(content: &str, resources: &str, more: &[String]) -> Vec<u8> {
    let mut data = format!(
        "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
         2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
         3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 99 99] /Contents 4 0 R \
         /Resources << {resources} >> >> endobj\n4 0 obj {} endobj\n",
        stream("", content)
    );
    for (number, object) in (5..).zip(more) {
        data += &format!("{number} 0 obj {object} endobj\n");
    }
    data += "trailer << /Root 1 0 R >>\n";
    data.into_bytes()
}

fn stream(dict: &str, data: &str) -> String {
    format!(
        "<< {dict} /Length {} >> stream\n{data}\nendstream",
        data.len()
    )
}

/// A form which draws another ten times, and so on, six deep: a million in all.
fn nested_forms() -> Vec<u8> {
    let form = "/Type /XObject /Subtype /Form /BBox [0 0 9 9]";
    let deeper = |number| {
        let dict = format!("{form} /Resources << /XObject << /F {number} 0 R >> >>");
        stream(&dict, &"/F Do ".repeat(10))
    };
    let mut forms: Vec<String> = (6..12).map(deeper).collect();
    forms.push(stream(form, "n"));
    document("/F Do", "/XObject << /F 5 0 R >>", &forms)
}

/// A pattern whose cell is painted with another, and so on, ten deep.
fn nested_patterns() -> Vec<u8> {
    let pattern = "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 40 40] /XStep 20 /YStep 20";
    let deeper = |number| {
        let dict = format!("{pattern} /Resources << /Pattern << /P {number} 0 R >> >>");
        stream(&dict, "/Pattern cs /P scn 0 0 40 40 re f")
    };
    let mut patterns: Vec<String> = (6..15).map(deeper).collect();
    patterns.push(stream(
        &format!("{pattern} /Resources << >>"),
        "0 0 9 9 re f",
    ));
    let content = "/Pattern cs /P scn 0 0 99 99 re f";
    document(content, "/Pattern << /P 5 0 R >>", &patterns)
}

#[test]
fn drawing_a_page_stops_at_the_deadline() {
    for (case, data) in [("forms", nested_forms()), ("patterns", nested_patterns())] {
        let options = || OpenOptions::default().limits(Limits::default().timeout(DEADLINE));
        let doc = Document::open(data.clone(), &options()).unwrap();
        let start = Instant::now();
        let drawn = render_png(&doc, 0, 1.0);
        assert!(
            matches!(drawn, Err(Error::Pdf(PdfError::Timeout))),
            "{case}: {:?}",
            drawn.err()
        );
        assert!(
            start.elapsed() < 5 * DEADLINE,
            "{case}: {:?}",
            start.elapsed()
        );
        let start = Instant::now();
        let gray = grayscale(&data, 72.0, &options());
        assert!(
            matches!(gray, Err(Error::Pdf(PdfError::Timeout))),
            "{case}: {:?}",
            gray.err()
        );
        assert!(
            start.elapsed() < 5 * DEADLINE,
            "{case}: {:?}",
            start.elapsed()
        );
    }
}

/// Without a deadline, what reading the page takes counts as its cost.
#[test]
fn patterns_read_too_many_times_are_refused() {
    let mut limits = Limits::default();
    limits.max_page_cost = 10_000;
    let doc = Document::open(nested_patterns(), &OpenOptions::default().limits(limits)).unwrap();
    let start = Instant::now();
    let drawn = render_png(&doc, 0, 1.0);
    let what = match drawn {
        Err(Error::Pdf(PdfError::LimitExceeded { what })) => what,
        other => panic!("{:?}", other.err()),
    };
    assert_eq!(what, "max_page_cost");
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
}
