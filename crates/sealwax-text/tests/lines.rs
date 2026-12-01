//! The lines of a page: what stays in a line, and the lines as a reader sees them.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use sealwax_core::{Document, OpenOptions};
use sealwax_text::{search, text_blocks, words};

/// One page of 600 by 800 points drawing `content`, with /F1 Courier: each of its glyphs
/// advances by 0.6 em.
fn page(content: &str) -> Document {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R >> >> >>"
            .to_owned(),
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>".to_owned(),
    ];
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (index, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", index + 1).as_bytes());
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
    Document::open(out, &OpenOptions::default()).unwrap()
}

/// The lines `text_blocks` reads, each as its words joined by a space.
fn block_lines(doc: &Document) -> Vec<String> {
    text_blocks(doc, 0, false)
        .unwrap()
        .into_iter()
        .flat_map(|block| block.lines)
        .map(|line| {
            let words: Vec<&str> = line.words.iter().map(|word| word.text.as_str()).collect();
            words.join(" ")
        })
        .collect()
}

fn word_texts(doc: &Document) -> Vec<String> {
    words(doc, 0, false)
        .unwrap()
        .into_iter()
        .map(|word| word.text)
        .collect()
}

#[test]
fn a_superscript_stays_in_its_word_and_in_its_line() {
    // Raised by 0.48 em at nearly the size of the text, as a style sheet's `super` does.
    let doc = page(
        "BT /F1 10 Tf 50 700 Td (le 1) Tj 4.8 Ts /F1 9.7 Tf (er) Tj 0 Ts /F1 10 Tf \
         ( janvier) Tj 0 -12 Td (suite) Tj ET",
    );
    assert_eq!(word_texts(&doc), ["le", "1er", "janvier", "suite"]);
    assert_eq!(block_lines(&doc), ["le 1er janvier", "suite"]);
    let found = search(&doc, 0, "1er janvier", false).unwrap();
    assert_eq!(found.len(), 1, "one occurrence");
    assert_eq!(found[0].len(), 1, "on one line");
}

#[test]
fn a_subscript_stays_in_its_word() {
    // Lowered by 0.45 em.
    let doc =
        page("BT /F1 10 Tf 50 700 Td (H) Tj -4.5 Ts /F1 7 Tf (2) Tj 0 Ts /F1 10 Tf (O pur) Tj ET");
    assert_eq!(word_texts(&doc), ["H2O", "pur"]);
    assert_eq!(block_lines(&doc), ["H2O pur"]);
}

#[test]
fn a_note_call_against_a_word_stays_with_it() {
    let doc = page(
        "BT /F1 10 Tf 50 700 Td (la note) Tj 5 Ts /F1 6 Tf (3) Tj 0 Ts /F1 10 Tf ( suit) Tj ET",
    );
    assert_eq!(word_texts(&doc), ["la", "note3", "suit"]);
    assert_eq!(block_lines(&doc), ["la note3 suit"]);
}

#[test]
fn what_does_not_follow_on_the_line_still_starts_another() {
    // Raised as a superscript is, but far to the right; then a line close below.
    let doc = page(
        "BT /F1 10 Tf 50 700 Td (gauche) Tj 1 0 0 1 300 704.8 Tm (droite) Tj \
         1 0 0 1 50 692 Tm (dessous) Tj ET",
    );
    assert_eq!(block_lines(&doc), ["gauche", "droite", "dessous"]);
}
