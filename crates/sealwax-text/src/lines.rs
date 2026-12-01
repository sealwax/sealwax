//! The lines of a page as a reader sees them: the lines of the layout joined along the writing.

use sealwax_core::{Document, Result};

use crate::breaks::SAME_DIRECTION;
use crate::envelope::include;
use crate::layout::{TextLine, text_blocks};

/// How much of the lower of two lines the other must cover, across the writing, to be read on
/// the same visual line.
const SHARED_HEIGHT: f64 = 0.5;

/// The lines of the page as a reader sees them, in content order: the lines of [`text_blocks`],
/// each joined to the one just before it in the content when it continues it, starting after its
/// end and at its height. The cells of a table row written one after the other, a value aligned
/// to the right of its label and the words of a justified line set far apart are one line each.
///
/// Only a line and the next one in the content are joined. Two columns of prose stay apart, the
/// first one first, as long as the second starts higher than the first ends; content written row
/// by row comes out row by row, and the cells of a table written column by column stay apart.
/// With `annotations`, the text of an annotation continues the page's like any other. A line
/// written near a diagonal is never joined. Each word keeps the indices it has in
/// [`text_blocks`].
///
/// # Errors
/// As [`text_blocks`].
pub fn text_lines(doc: &Document, page: usize, annotations: bool) -> Result<Vec<TextLine>> {
    let blocks = text_blocks(doc, page, annotations)?;
    let mut lines: Vec<TextLine> = Vec::new();
    for line in blocks.into_iter().flat_map(|block| block.lines) {
        match lines.last_mut() {
            Some(last) if continues(last, &line) => {
                include(&mut last.bbox, line.bbox);
                last.words.extend(line.words);
            }
            _ => lines.push(line),
        }
    }
    Ok(lines)
}

/// Where a line starts and ends along its writing, and how far it reaches across it.
struct Extents {
    start: f64,
    end: f64,
    low: f64,
    high: f64,
}

/// Whether `next` goes on the visual line of `line`: written in the same direction, starting
/// after its end, and sharing at least half the height of the lower of the two.
fn continues(line: &TextLine, next: &TextLine) -> bool {
    let [dx, dy] = line.direction;
    if dx * next.direction[0] + dy * next.direction[1] < SAME_DIRECTION {
        return false;
    }
    let (Some(a), Some(b)) = (extents(line, [dx, dy]), extents(next, [dx, dy])) else {
        return false;
    };
    let shared = a.high.min(b.high) - a.low.max(b.low);
    let lower = (a.high - a.low).min(b.high - b.low);
    // A start can fall a hair before an end: kerning, a glyph box that leans.
    b.start >= a.end - 0.1 * lower && shared >= SHARED_HEIGHT * lower
}

/// The extents of `line` along `direction` (a unit vector, the line's own or one close to it)
/// and across it. The box of a line is aligned with the page: for a line that is not, it is
/// that of a rectangle turned by the direction, whose length and height it still tells apart.
/// None near a diagonal, where it no longer does.
fn extents(line: &TextLine, [dx, dy]: [f64; 2]) -> Option<Extents> {
    let [x0, y0, x1, y1] = line.bbox;
    let (cos, sin) = (dx.abs(), dy.abs());
    let turn = cos * cos - sin * sin;
    if turn.abs() < 0.2 {
        return None;
    }
    let (width, height) = (x1 - x0, y1 - y0);
    let along = (width * cos - height * sin) / turn;
    let across = (height * cos - width * sin) / turn;
    if along < 0.0 || across <= 0.0 {
        return None;
    }
    let (x, y) = (f64::midpoint(x0, x1), f64::midpoint(y0, y1));
    let (center_along, center_across) = (x * dx + y * dy, y * dx - x * dy);
    Some(Extents {
        start: center_along - along / 2.0,
        end: center_along + along / 2.0,
        low: center_across - across / 2.0,
        high: center_across + across / 2.0,
    })
}
