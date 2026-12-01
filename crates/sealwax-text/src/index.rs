//! The letters of a page as a phrase is searched in them: folded, in content order, each with
//! the place it is drawn at.

use hayro_interpret::kurbo::Vec2;
use sealwax_core::{Document, Result};

use crate::breaks::Break;
use crate::envelope::{Corners, Envelope, xy};

/// A highlight in default PDF user space. Corners are top left, top right, bottom left,
/// bottom right relative to the direction of writing.
pub type TextQuad = [[f64; 2]; 4];

#[derive(Default)]
pub(crate) struct SearchIndex {
    text: String,
    letters: Vec<Letter>,
    line: usize,
    hyphen: bool,
}

struct Letter {
    start: usize,
    end: usize,
    line: usize,
    direction: Vec2,
    quad: Corners,
}

impl SearchIndex {
    pub(crate) fn push(&mut self, ch: char, quad: Corners, dir: Vec2, boundary: Break) {
        if boundary >= Break::Line {
            self.line += 1;
        }
        if boundary >= Break::Word && !self.text.is_empty() {
            if boundary == Break::Line && self.hyphen {
                if let Some(hyphen) = self.letters.pop() {
                    self.text.truncate(hyphen.start);
                }
            } else {
                self.text.push(' ');
            }
        }
        self.hyphen = matches!(ch, '-' | '\u{ad}' | '\u{2010}');
        let start = self.text.len();
        push_folded(&mut self.text, ch);
        self.letters.push(Letter {
            start,
            end: self.text.len(),
            line: self.line,
            direction: dir,
            quad,
        });
    }

    pub(crate) fn find(&self, doc: &Document, needle: &str) -> Result<Vec<Vec<TextQuad>>> {
        let mut folded = String::new();
        let mut space = false;
        for (i, ch) in needle.chars().enumerate() {
            if i.is_multiple_of(4096) {
                doc.check_time()?;
            }
            if ch.is_whitespace() {
                space = !folded.is_empty();
                continue;
            }
            if space {
                folded.push(' ');
                space = false;
            }
            push_folded(&mut folded, ch);
            if folded.len() > self.text.len() {
                return Ok(Vec::new());
            }
        }
        if folded.is_empty() {
            return Ok(Vec::new());
        }
        let mut hits = Vec::new();
        let mut cursor = 0;
        let mut previous_span = None;
        for (start, _) in self.text.match_indices(&folded) {
            let end = start + folded.len();
            while cursor < self.letters.len() && self.letters[cursor].end <= start {
                cursor += 1;
            }
            let mut quads = Vec::new();
            let mut current: Option<(usize, Envelope)> = None;
            let mut i = cursor;
            while let Some(letter) = self.letters.get(i).filter(|l| l.start < end) {
                if let Some((line, area)) = &mut current
                    && *line == letter.line
                {
                    area.extend(letter.quad);
                } else {
                    if let Some((_, area)) = current.take() {
                        quads.push(area.corners().map(xy));
                    }
                    current = Some((letter.line, Envelope::new(letter.quad, letter.direction)));
                }
                i += 1;
                if i.is_multiple_of(4096) {
                    doc.check_time()?;
                }
            }
            if let Some((_, area)) = current {
                quads.push(area.corners().map(xy));
            }
            // Multiple folded letters can belong to the same source character (ß → ss).
            if !quads.is_empty() && previous_span != Some((cursor, i)) {
                hits.push(quads);
                previous_span = Some((cursor, i));
            }
        }
        doc.check_time()?;
        Ok(hits)
    }
}

fn push_folded(text: &mut String, ch: char) {
    if ch.is_ascii() {
        text.push(ch.to_ascii_lowercase());
    } else {
        text.push_str(&unicase::UniCase::unicode(ch.encode_utf8(&mut [0; 4])).to_folded_case());
    }
}
