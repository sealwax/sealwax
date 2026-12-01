//! How a text drawn on a page is laid: the standard font it is set in.

/// The standard fonts text is drawn in, with their height in em (ascent to descent), and the
/// short names PyMuPDF knows them by.
const TEXT_FONTS: [(&str, &str, f64); 12] = [
    ("Helvetica", "helv", 1.374),
    ("Helvetica-Bold", "hebo", 1.377),
    ("Helvetica-Oblique", "heit", 1.354),
    ("Helvetica-BoldOblique", "hebi", 1.382),
    ("Times-Roman", "tiro", 1.334),
    ("Times-Bold", "tibo", 1.385),
    ("Times-Italic", "tiit", 1.221),
    ("Times-BoldItalic", "tibi", 1.296),
    ("Courier", "cour", 1.249),
    ("Courier-Bold", "cobo", 1.4),
    ("Courier-Oblique", "coit", 1.237),
    ("Courier-BoldOblique", "cobi", 1.39),
];

/// The standard font named `name` (its name or PyMuPDF's), and its height in em.
pub(crate) fn text_font(name: &str) -> Option<(&'static str, f64)> {
    TEXT_FONTS
        .iter()
        .find(|(full, short, _)| *full == name || *short == name)
        .map(|(full, _, height)| (*full, *height))
}
