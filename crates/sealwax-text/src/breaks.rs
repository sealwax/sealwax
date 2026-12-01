//! Where the text of a page breaks: what the place of a glyph after another says of the word, the
//! line and the block it belongs to.

use hayro_interpret::kurbo::{Point, Vec2};

use crate::TextGlyph;

/// How far across the writing, in ems of the larger of two glyphs, the one that follows on the
/// line may be drawn and stay in it: more than a superscript rises, less than two lines of one
/// size are apart.
const SCRIPT_SHIFT: f64 = 0.7;

/// Two directions are the same writing when their unit vectors multiply to this at least.
pub(crate) const SAME_DIRECTION: f64 = 0.995;

#[derive(Clone, Copy)]
pub(crate) struct Placement {
    pub(crate) origin: Point,
    pub(crate) end: Point,
    pub(crate) direction: Vec2,
    pub(crate) size: f64,
    annotation: bool,
}

impl Placement {
    pub(crate) fn from_glyph(g: &TextGlyph) -> Self {
        Self {
            origin: Point::new(g.origin[0], g.origin[1]),
            end: Point::new(g.end[0], g.end[1]),
            direction: Vec2::new(g.direction[0], g.direction[1]),
            size: g.size,
            annotation: g.annotation,
        }
    }

    pub(crate) fn gap(self, next: Self) -> Break {
        // Measure the unpainted advance and the baseline offset in ems. Thus the same
        // decisions apply to downward and rotated writing as to horizontal writing.
        let delta = next.origin - self.end;
        let along = delta.dot(self.direction);
        let across = delta.cross(self.direction).abs();
        let em = self.size.max(next.size).max(f64::EPSILON);
        // A superscript or a subscript is raised or lowered by a third to a half of an em, and
        // follows on the line; the next line is a whole line lower, and starts far back. Under
        // a larger glyph, a line of small text is lower than its own em: it is another line.
        let follows = (-0.5 * em..0.9 * em).contains(&along);
        let shifted = across > SCRIPT_SHIFT * em || across > self.size.min(next.size);
        if self.annotation != next.annotation
            || self.direction.dot(next.direction) < SAME_DIRECTION
            || across > 1.6 * em
        {
            Break::Block
        } else if !follows || shifted {
            Break::Line
        } else if along > 0.15 * em {
            Break::Word
        } else {
            Break::None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Break {
    None,
    Word,
    Line,
    Block,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A glyph of 10 points written rightward from (`x`, `y`), 5 points wide.
    fn at(x: f64, y: f64) -> Placement {
        sized(x, y, 10.0)
    }

    /// The same, of `size` points.
    fn sized(x: f64, y: f64, size: f64) -> Placement {
        Placement {
            origin: Point::new(x, y),
            end: Point::new(x + 5.0, y),
            direction: Vec2::new(1.0, 0.0),
            size,
            annotation: false,
        }
    }

    /// The break before a glyph that starts `along` ems after the end of the one before it, and
    /// `across` ems above its baseline.
    fn after(along: f64, across: f64) -> Break {
        at(0.0, 0.0).gap(at(5.0 + along * 10.0, across * 10.0))
    }

    #[test]
    fn the_advance_left_blank_makes_a_word_then_a_line() {
        assert_eq!(after(0.0, 0.0), Break::None);
        assert_eq!(after(0.1, 0.0), Break::None);
        assert_eq!(after(0.2, 0.0), Break::Word);
        assert_eq!(after(0.8, 0.0), Break::Word);
        assert_eq!(after(1.0, 0.0), Break::Line);
        // A glyph drawn back over the one before it, as kerning does, then too far back.
        assert_eq!(after(-0.4, 0.0), Break::None);
        assert_eq!(after(-0.6, 0.0), Break::Line);
    }

    #[test]
    fn the_offset_across_the_writing_makes_a_line_then_a_block() {
        assert_eq!(after(0.0, 0.3), Break::None);
        assert_eq!(after(0.0, 0.8), Break::Line);
        // The next line of a paragraph, then one too far below to belong to it.
        assert_eq!(after(-20.0, -1.2), Break::Line);
        assert_eq!(after(-20.0, -1.7), Break::Block);
    }

    #[test]
    fn a_glyph_raised_or_lowered_that_follows_on_the_line_stays_in_it() {
        // Glued to the glyph before it, it stays in the word; after a blank, it starts one.
        assert_eq!(after(0.0, 0.5), Break::None);
        assert_eq!(after(0.0, -0.5), Break::None);
        assert_eq!(after(0.0, 0.65), Break::None);
        assert_eq!(after(0.0, 0.75), Break::Line);
        assert_eq!(after(0.3, 0.5), Break::Word);
        assert_eq!(after(0.3, -0.5), Break::Word);
        // Raised as far, a glyph that does not follow is another line.
        assert_eq!(after(1.0, 0.5), Break::Line);
        assert_eq!(after(-20.0, -0.5), Break::Line);
    }

    #[test]
    fn small_text_a_line_under_a_larger_glyph_is_another_line() {
        // A heading of 24 points, then text of 10 points 16 points lower, from under its end:
        // two thirds of the heading's em, but more than the em of the text.
        let heading = sized(0.0, 0.0, 24.0);
        assert_eq!(heading.gap(sized(0.0, -16.0, 10.0)), Break::Line);
        // A note call of 6 points raised by 5 stays with the 10 points it follows, and so
        // does the text that comes back down after it.
        let word = at(0.0, 0.0);
        let call = sized(5.0, 5.0, 6.0);
        assert_eq!(word.gap(call), Break::None);
        assert_eq!(call.gap(at(10.0, 0.0)), Break::None);
    }

    #[test]
    fn another_direction_or_an_annotation_starts_a_block() {
        let first = at(0.0, 0.0);
        let mut turned = at(5.0, 0.0);
        turned.direction = Vec2::new(0.0, 1.0);
        assert_eq!(first.gap(turned), Break::Block);
        let mut annotation = at(5.0, 0.0);
        annotation.annotation = true;
        assert_eq!(first.gap(annotation), Break::Block);
    }
}
