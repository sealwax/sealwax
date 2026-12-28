#![no_main]
//! Convert UTF-8 HTML, including inline CSS, and reopen the result.

use libfuzzer_sys::fuzz_target;
use sealwax_core::{Document, Limits, OpenOptions, SaveOptions};
use sealwax_html::{HtmlOptions, html_to_pdf};

fuzz_target!(|data: &str| {
    let Ok(pdf) = html_to_pdf(data, &HtmlOptions::default(), &Limits::default()) else {
        return;
    };
    let doc = pdf.composed.document;
    let saved = doc
        .save(&SaveOptions::default())
        .expect("a composed document saves");
    let reopened = Document::open(saved, &OpenOptions::default()).expect("and reads back");
    assert_eq!(reopened.page_count(), doc.page_count());
});
