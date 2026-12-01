//! How a text drawn on a page is laid: the standard font it is set in, the width of a line, and
//! the matrix that turns it around its point.

use crate::text::{width, width_bold};

/// Whose advance widths a standard font has.
#[derive(Clone, Copy)]
enum Widths {
    Helvetica,
    HelveticaBold,
    /// 0.6 em a glyph.
    Courier,
    /// Not held here.
    Unknown,
}

/// A standard font text is drawn in.
#[derive(Clone, Copy)]
pub(crate) struct Face {
    /// Its name, as a font dictionary gives it.
    pub(crate) name: &'static str,
    /// Its height in em, from its descent to its ascent.
    pub(crate) height: f64,
    widths: Widths,
}

/// The standard fonts text is drawn in: their name, the short name PyMuPDF knows them by, their
/// height in em (ascent to descent), and whose widths they have, an oblique face being as wide
/// as its upright one.
const FACES: [(&str, &str, f64, Widths); 12] = [
    ("Helvetica", "helv", 1.374, Widths::Helvetica),
    ("Helvetica-Bold", "hebo", 1.377, Widths::HelveticaBold),
    ("Helvetica-Oblique", "heit", 1.354, Widths::Helvetica),
    (
        "Helvetica-BoldOblique",
        "hebi",
        1.382,
        Widths::HelveticaBold,
    ),
    ("Times-Roman", "tiro", 1.334, Widths::Unknown),
    ("Times-Bold", "tibo", 1.385, Widths::Unknown),
    ("Times-Italic", "tiit", 1.221, Widths::Unknown),
    ("Times-BoldItalic", "tibi", 1.296, Widths::Unknown),
    ("Courier", "cour", 1.249, Widths::Courier),
    ("Courier-Bold", "cobo", 1.4, Widths::Courier),
    ("Courier-Oblique", "coit", 1.237, Widths::Courier),
    ("Courier-BoldOblique", "cobi", 1.39, Widths::Courier),
];

/// The standard font named `name` (its name or PyMuPDF's).
pub(crate) fn face(name: &str) -> Option<Face> {
    FACES
        .iter()
        .find(|(full, short, ..)| *full == name || *short == name)
        .map(|(name, _, height, widths)| Face {
            name,
            height: *height,
            widths: *widths,
        })
}

impl Face {
    /// The width of `encoded` (WinAnsiEncoding) at `size`; None for a font whose widths are not
    /// held.
    pub(crate) fn line_width(self, encoded: &[u8], size: f64) -> Option<f64> {
        match self.widths {
            Widths::Helvetica => Some(width(encoded, size)),
            Widths::HelveticaBold => Some(width_bold(encoded, size)),
            #[allow(clippy::cast_precision_loss)]
            Widths::Courier => Some(0.6 * size * encoded.len() as f64),
            Widths::Unknown => None,
        }
    }
}

/// Where the point of a text is on the baseline of each of its lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextAnchor {
    /// At its start.
    #[default]
    Start,
    /// In its middle: the line is centred on the point, along its baseline.
    Center,
    /// At its end.
    End,
}

/// How a text is laid on the page: turned around its point, painted through, its point on the
/// baseline of each line.
#[derive(Clone, Copy)]
pub(crate) struct Laid {
    pub(crate) angle: f64,
    pub(crate) opacity: f64,
    pub(crate) anchor: TextAnchor,
}

impl Laid {
    /// The text matrix of a line whose baseline starts `down` points under the first one's and
    /// which is `width` points wide, for a text at `at`: in the frame of the page as it shows,
    /// y down, upright text is `1 0 0 -1`.
    pub(crate) fn matrix(self, at: [f64; 2], down: f64, width: f64) -> [f64; 6] {
        let (sin, cos) = self.angle.to_radians().sin_cos();
        let back = match self.anchor {
            TextAnchor::Start => 0.0,
            TextAnchor::Center => width / 2.0,
            TextAnchor::End => width,
        };
        [
            cos,
            -sin,
            -sin,
            -cos,
            at[0] + down * sin - back * cos,
            at[1] + down * cos + back * sin,
        ]
    }
}
