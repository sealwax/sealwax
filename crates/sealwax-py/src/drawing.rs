//! What is drawn on pages: text, lines, rectangles, and links to addresses.

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;

use crate::document::Document;
use crate::errors::run;

#[pymethods]
impl Document {
    /// Draw `text` on page `page_index` (from 0), the first line's baseline passing through
    /// `point` (x, y) on the page as it shows (turned by its rotation, from the top-left corner
    /// of its crop box, y down, in points); `\n` starts the next line, the font's height below.
    /// `font` is a standard font but Symbol and ZapfDingbats, by its name ("Helvetica-Bold") or
    /// PyMuPDF's ("hebo"), not embedded, in WinAnsiEncoding (French accents included); `color`
    /// fills it (RGB, 0 to 1). The text is upright unless `angle` turns it around `point`, in
    /// degrees, counter-clockwise on the page as it shows; `opacity` (0 to 1) lets the page show
    /// through it, as a watermark does. `anchor` says where `point` is on the baseline of each
    /// line: "start", "center" (the line is centred on it, along the baseline) or "end";
    /// "center" and "end" take Helvetica and Courier, in every weight and slant, not Times.
    /// Returns the characters the font cannot show, drawn as `?`. `ValueError` for a page, font,
    /// size (0 to 1,000), color, angle, opacity or anchor it cannot take; nothing is drawn then.
    #[pyo3(signature = (page_index, point, text, *, font="Helvetica", size=11.0, color=(0.0, 0.0, 0.0), angle=0.0, opacity=1.0, anchor="start"))]
    #[allow(clippy::too_many_arguments)]
    fn insert_text(
        &mut self,
        py: Python<'_>,
        page_index: usize,
        point: (f64, f64),
        text: &str,
        font: &str,
        size: f64,
        color: (f64, f64, f64),
        angle: f64,
        opacity: f64,
        anchor: &str,
    ) -> PyResult<usize> {
        let anchor = match anchor {
            "start" => pdf::annots::TextAnchor::Start,
            "center" => pdf::annots::TextAnchor::Center,
            "end" => pdf::annots::TextAnchor::End,
            _ => {
                return Err(PyValueError::new_err(
                    "anchor must be \"start\", \"center\" or \"end\"",
                ));
            }
        };
        let shape = pdf::annots::Shape::Text {
            at: [point.0, point.1],
            text: text.to_owned(),
            font: font.to_owned(),
            size,
            color: [color.0, color.1, color.2],
            angle,
            opacity,
            anchor,
        };
        let inner = &mut self.inner;
        run(py, || {
            Ok(pdf::annots::draw_shapes(inner, page_index, &[shape])?)
        })
    }

    /// Draw a straight line from `start` to `end` (x, y on the page as it shows, as
    /// `insert_text` takes them) on page `page_index`, `width` points wide in `color` (RGB, 0 to
    /// 1). `ValueError` for a page or a value it cannot take.
    #[pyo3(signature = (page_index, start, end, *, width=1.0, color=(0.0, 0.0, 0.0)))]
    fn draw_line(
        &mut self,
        py: Python<'_>,
        page_index: usize,
        start: (f64, f64),
        end: (f64, f64),
        width: f64,
        color: (f64, f64, f64),
    ) -> PyResult<()> {
        let shape = pdf::annots::Shape::Line {
            from: [start.0, start.1],
            to: [end.0, end.1],
            width,
            color: [color.0, color.1, color.2],
        };
        let inner = &mut self.inner;
        run(py, || {
            Ok(pdf::annots::draw_shapes(inner, page_index, &[shape]).map(|_| ())?)
        })
    }

    /// Draw the rectangle `rect` (x1, y1, x2, y2 on the page as it shows, as `insert_text`
    /// takes points) on page `page_index`: its border `width` points wide in `color`, filled
    /// with `fill` (RGB, 0 to 1; None for no border or no filling, not both). `ValueError` for a
    /// page or a value it cannot take.
    #[pyo3(signature = (page_index, rect, *, width=1.0, color=Some((0.0, 0.0, 0.0)), fill=None))]
    fn draw_rect(
        &mut self,
        py: Python<'_>,
        page_index: usize,
        rect: (f64, f64, f64, f64),
        width: f64,
        color: Option<(f64, f64, f64)>,
        fill: Option<(f64, f64, f64)>,
    ) -> PyResult<()> {
        let shape = pdf::annots::Shape::Rectangle {
            rect: [rect.0, rect.1, rect.2, rect.3],
            width,
            color: color.map(|c| [c.0, c.1, c.2]),
            fill: fill.map(|c| [c.0, c.1, c.2]),
        };
        let inner = &mut self.inner;
        run(py, || {
            Ok(pdf::annots::draw_shapes(inner, page_index, &[shape]).map(|_| ())?)
        })
    }

    /// Add a link to the address `uri` over `rect` (x1, y1, x2, y2 on the page as it shows, as
    /// `add_field` takes it) on page `page_index`, without a border. `ValueError` for a page, a
    /// rectangle without area or an empty address.
    fn add_link(
        &mut self,
        py: Python<'_>,
        page_index: usize,
        rect: (f64, f64, f64, f64),
        uri: &str,
    ) -> PyResult<()> {
        let inner = &mut self.inner;
        run(py, || {
            Ok(pdf::annots::add_link(
                inner,
                page_index,
                [rect.0, rect.1, rect.2, rect.3],
                uri,
            )?)
        })
    }
}
