//! The lines of a page: what stays in a line, and the lines as a reader sees them.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use sealwax_core::{Document, OpenOptions};
use sealwax_text::{search, text_blocks, text_lines, words};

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

/// The lines `text_lines` reads, each as its words joined by a space.
fn visual_lines(doc: &Document) -> Vec<String> {
    text_lines(doc, 0, false)
        .unwrap()
        .into_iter()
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
fn a_superscript_within_a_replacement_text_stays_in_its_word() {
    // One `/ActualText` over the digit and its raised letters: one word, not two rows.
    let doc = page(
        "BT /F1 10 Tf 50 700 Td /Span << /ActualText (1er) >> BDC (1) Tj 4.8 Ts (er) Tj EMC \
         0 Ts ( janvier) Tj ET",
    );
    assert_eq!(word_texts(&doc), ["1er", "janvier"]);
    assert_eq!(block_lines(&doc), ["1er janvier"]);
}

#[test]
fn small_text_under_a_large_glyph_is_not_its_word() {
    // A heading of one letter, then a line of text starting under its end.
    let doc = page(
        "BT /F1 24 Tf 1 0 0 1 50 720 Tm (I) Tj /F1 10 Tf 1 0 0 1 60 704 Tm (Introduction) Tj ET",
    );
    assert_eq!(word_texts(&doc), ["I", "Introduction"]);
    assert_eq!(block_lines(&doc), ["I", "Introduction"]);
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

#[test]
fn the_cells_of_a_row_are_one_visual_line() {
    let doc = page(
        "BT /F1 10 Tf 1 0 0 1 50 700 Tm (Dossier client) Tj 1 0 0 1 400 700 Tm (7 ans) Tj \
         1 0 0 1 50 684 Tm (Registre) Tj 1 0 0 1 400 684 Tm (5 ans) Tj ET",
    );
    assert_eq!(
        block_lines(&doc),
        ["Dossier client", "7 ans", "Registre", "5 ans"]
    );
    assert_eq!(
        visual_lines(&doc),
        ["Dossier client 7 ans", "Registre 5 ans"]
    );
    let lines = text_lines(&doc, 0, false).unwrap();
    // The line covers both cells, and a word says where `text_blocks` has it.
    assert!((lines[0].bbox[0] - 50.0).abs() < 0.01 && (lines[0].bbox[2] - 430.0).abs() < 0.01);
    let ans = &lines[0].words[3];
    assert_eq!((ans.text.as_str(), ans.line, ans.word), ("ans", 1, 1));
}

#[test]
fn a_value_set_lower_at_the_right_of_its_label_is_on_its_line() {
    // The value's baseline is 0.46 em under the label's, as a taller line box sets it.
    let doc = page(
        "BT /F1 11 Tf 1 0 0 1 60 720 Tm (Lieu,) Tj 1 0 0 1 390 714.94 Tm (le 1) Tj 5.28 Ts (er) Tj \
         0 Ts ( jour) Tj ET",
    );
    assert_eq!(block_lines(&doc), ["Lieu,", "le 1er jour"]);
    assert_eq!(visual_lines(&doc), ["Lieu, le 1er jour"]);
}

#[test]
fn the_words_of_a_justified_line_set_far_apart_are_one_visual_line() {
    let doc = page(
        "BT /F1 10 Tf 1 0 0 1 50 700 Tm (afin) Tj 1 0 0 1 110 700 Tm (de garder) Tj \
         1 0 0 1 200 700 Tm (la) Tj 1 0 0 1 50 688 Tm (fin du texte.) Tj ET",
    );
    assert_eq!(
        block_lines(&doc),
        ["afin", "de garder", "la", "fin du texte."]
    );
    assert_eq!(visual_lines(&doc), ["afin de garder la", "fin du texte."]);
}

#[test]
fn two_columns_of_prose_stay_apart_the_first_one_first() {
    let doc = page(
        "BT /F1 10 Tf 1 0 0 1 50 700 Tm (gauche un) Tj 1 0 0 1 50 688 Tm (gauche deux) Tj \
         1 0 0 1 320 700 Tm (droite un) Tj 1 0 0 1 320 688 Tm (droite deux) Tj ET",
    );
    assert_eq!(
        visual_lines(&doc),
        ["gauche un", "gauche deux", "droite un", "droite deux"]
    );
}

#[test]
fn a_line_drawn_back_over_another_or_turned_is_not_joined() {
    // The same place twice, as a bold made of two strokes, then a line written upward.
    let doc = page(
        "BT /F1 10 Tf 1 0 0 1 50 700 Tm (gras) Tj 1 0 0 1 50.3 700 Tm (gras) Tj \
         0 1 -1 0 300 700 Tm (monte) Tj ET",
    );
    assert_eq!(visual_lines(&doc), ["gras", "gras", "monte"]);
    assert!(
        text_lines(&doc, 1, false).is_err(),
        "a page the document lacks"
    );
}

/// A table of two rows and two columns turned by `degrees` around the middle of the page, its
/// cells drawn in the order `cells` gives (row, column).
fn turned_table(degrees: f64, cells: [(usize, usize); 4]) -> Document {
    let texts = [
        ["Dossier client de la societe anonyme", "7 ans"],
        ["Registre des incidents de securite x", "5 ans"],
    ];
    let (sin, cos) = degrees.to_radians().sin_cos();
    let mut content = "BT /F1 10 Tf".to_owned();
    for (row, column) in cells {
        #[allow(clippy::cast_precision_loss)]
        let (x, y) = (column as f64 * 300.0 - 260.0, row as f64 * -14.0);
        content += &format!(
            " {cos:.6} {sin:.6} {:.6} {cos:.6} {:.3} {:.3} Tm ({}) Tj",
            -sin,
            300.0 + x * cos - y * sin,
            400.0 + x * sin + y * cos,
            texts[row][column]
        );
    }
    page(&(content + " ET"))
}

#[test]
fn turned_lines_are_joined_along_their_writing_not_along_the_page() {
    let rows = [
        "Dossier client de la societe anonyme 7 ans",
        "Registre des incidents de securite x 5 ans",
    ];
    // A scan a few degrees off, a slanted title, text written up the page.
    for degrees in [0.0, 3.0, 30.0, 60.0, 90.0, 183.0] {
        // Row by row, each cell continues the one before it.
        let by_row = turned_table(degrees, [(0, 0), (0, 1), (1, 0), (1, 1)]);
        assert_eq!(visual_lines(&by_row), rows, "{degrees} degrees");
        // Column by column, the second row's first cell is not on the first row's line, though
        // the boxes of two long lines turned on the page overlap.
        let by_column = turned_table(degrees, [(0, 0), (1, 0), (0, 1), (1, 1)]);
        assert_eq!(visual_lines(&by_column).len(), 4, "{degrees} degrees");
    }
    // Near a diagonal a box no longer tells a line's length from its height: nothing is joined.
    let diagonal = turned_table(45.0, [(0, 0), (0, 1), (1, 0), (1, 1)]);
    assert_eq!(visual_lines(&diagonal).len(), 4);
}
