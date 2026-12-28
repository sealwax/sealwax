//! Convert synthetic HTML and inspect the saved PDF with sealwax.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use sealwax_core::{Document, Error, Limits, OpenOptions, SaveOptions};
use sealwax_html::{HtmlOptions, html_to_pdf};

fn converted(html: &str, css: &str) -> Document {
    let options = HtmlOptions::default().css(css);
    let result = html_to_pdf(html, &options, &Limits::default()).unwrap();
    assert!(
        result.composed.skipped.is_empty(),
        "{:?}",
        result.composed.skipped
    );
    assert!(
        result.not_described.is_empty(),
        "{:?}",
        result.not_described
    );
    let data = result
        .composed
        .document
        .save(&SaveOptions::default())
        .unwrap();
    Document::open(data, &OpenOptions::default()).unwrap()
}

fn text(doc: &Document, page: usize) -> String {
    sealwax_text::glyphs(doc, page, false)
        .unwrap()
        .into_iter()
        .filter_map(|g| g.text)
        .collect::<String>()
        .split_whitespace()
        .collect()
}

#[test]
fn print_styles_paginate_and_embed_searchable_text() {
    let doc = converted(
        include_str!("data/report.html"),
        r#"@page {size: 400pt 600pt; margin:30pt; @bottom-center {content:counter(page) "/" counter(pages)}}"#,
    );
    assert_eq!(doc.page_count(), 2);
    assert_eq!(text(&doc, 0), "MontréalReçunuméro421/2");
    assert_eq!(text(&doc, 1), "Suitefin2/2");
}

#[test]
fn input_bytes_and_deadline_are_checked_before_layout() {
    let opts = HtmlOptions::default().css("p {color:red}");
    let mut limits = Limits::default();
    limits.max_unpacked_bytes = 15;
    assert!(matches!(
        html_to_pdf("<p>Hello</p>", &opts, &limits),
        Err(Error::LimitExceeded {
            what: "max_unpacked_bytes"
        })
    ));
    let expired = Limits::default().timeout(Duration::ZERO);
    assert!(matches!(
        html_to_pdf("content", &opts, &expired),
        Err(Error::Timeout)
    ));
}

#[test]
fn limit_page_links_and_text() {
    let mut limits = Limits::default();
    limits.max_annotations = 0;
    assert!(matches!(
        html_to_pdf(
            r#"<a href="https://example.org/">Link</a>"#,
            &HtmlOptions::default(),
            &limits
        ),
        Err(Error::LimitExceeded {
            what: "max_annotations"
        })
    ));
    limits.max_shown_bytes = 1;
    assert!(matches!(
        html_to_pdf("<p>Text</p>", &HtmlOptions::default(), &limits),
        Err(Error::LimitExceeded {
            what: "max_shown_bytes"
        })
    ));
}
