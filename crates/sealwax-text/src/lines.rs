//! The lines of a page as a reader sees them: the lines of the layout joined along the writing.

use sealwax_core::{Document, Result};

use crate::Bounds;
use crate::layout::{TextLine, text_blocks};

/// How much of the lower of two lines the other must cover, across the writing, to be read on
/// the same visual line.
const SHARED_HEIGHT: f64 = 0.5;

/// The lines of the page as a reader sees them, in content order: the lines of [`text_blocks`],
/// each joined to the lines that follow it in the content when they continue it, starting after
/// its end and at its height. The cells of a table row, a value aligned to the right of its label
/// and the words of a justified line set far apart are one line each. Columns of prose stay
/// apart, the first one first: the lines of the second do not follow those of the first in the
/// content. Each word keeps the indices it has in [`text_blocks`].
///
/// # Errors
/// As [`text_blocks`].
pub fn text_lines(doc: &Document, page: usize, annotations: bool) -> Result<Vec<TextLine>> {
    let blocks = text_blocks(doc, page, annotations)?;
    let mut lines: Vec<TextLine> = Vec::new();
    for line in blocks.into_iter().flat_map(|block| block.lines) {
        match lines.last_mut() {
            Some(last) if continues(last, &line) => {
                last.bbox = union(last.bbox, line.bbox);
                last.words.extend(line.words);
            }
            _ => lines.push(line),
        }
    }
    Ok(lines)
}

/// Whether `next` goes on the visual line of `line`: written in the same direction, starting
/// after its end, and sharing at least half the height of the lower of the two.
fn continues(line: &TextLine, next: &TextLine) -> bool {
    let [dx, dy] = line.direction;
    if dx * next.direction[0] + dy * next.direction[1] < 0.995 {
        return false;
    }
    let (_, end) = extent(line.bbox, [dx, dy]);
    let (next_start, _) = extent(next.bbox, [dx, dy]);
    let (low, high) = extent(line.bbox, [-dy, dx]);
    let (next_low, next_high) = extent(next.bbox, [-dy, dx]);
    let shared = high.min(next_high) - low.max(next_low);
    let lower = (high - low).min(next_high - next_low);
    // Boxes are rounded outward: a line that starts a hair before the end has not gone back.
    next_start >= end - 0.1 * lower && shared >= SHARED_HEIGHT * lower
}

/// Where `bbox` starts and ends along `axis`, a unit vector.
fn extent(bbox: Bounds, axis: [f64; 2]) -> (f64, f64) {
    let [x0, y0, x1, y1] = bbox;
    let along = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(|(x, y)| x * axis[0] + y * axis[1]);
    (
        along.iter().copied().fold(f64::INFINITY, f64::min),
        along.iter().copied().fold(f64::NEG_INFINITY, f64::max),
    )
}

fn union(a: Bounds, b: Bounds) -> Bounds {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}
