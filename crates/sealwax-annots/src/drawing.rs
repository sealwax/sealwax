//! Text, lines and rectangles drawn on a page, and links to addresses: what test fixtures put on
//! pages. Positions are given on the page as it shows (turned by its rotation, from the top-left
//! corner of its crop box, y down, in points), as fields are; text reads upright as it shows,
//! unless it is turned.
//!
//! Each call draws a form XObject after the page's content. Text is set in a standard font,
//! not embedded, in `WinAnsiEncoding`; a line of text is the font's height (from its descent to
//! its ascent, as MuPDF reads the fonts it draws standard fonts with) below the line before.

use std::fmt::Write as _;
use std::io::Write as _;

use sealwax_core::{Dict, Document, Name, ObjId, Object, Rect, Stream};

use crate::acroform::{shown_matrix, shown_to_user};
use crate::annotate;
use crate::page::{self, Placed};
use crate::pdf;
use crate::text::{encode, literal, number};
pub use crate::text_layout::TextAnchor;
use crate::text_layout::{Laid, face};
use crate::{Error, Result};

/// What [`draw_shapes`] draws.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    /// Text whose first line's baseline passes through `at`, and starts at it unless `anchor`
    /// says otherwise; `\n` starts the next line. `font` is a standard font other than Symbol
    /// and ZapfDingbats, by its name (`Helvetica-Bold`) or PyMuPDF's (`hebo`); `color` fills it
    /// (RGB, 0 to 1). `angle` turns it around `at`, in degrees, counter-clockwise on the page as
    /// it shows; `opacity` (0 to 1) lets the page show through it. `anchor` says where `at` is
    /// on each line's baseline: its start, or its middle or its end, which take a font whose
    /// widths are held here (Helvetica and Courier, in every weight and slant, not Times).
    Text {
        at: [f64; 2],
        text: String,
        font: String,
        size: f64,
        color: [f64; 3],
        angle: f64,
        opacity: f64,
        anchor: TextAnchor,
    },
    /// A straight line, `width` points wide.
    Line {
        from: [f64; 2],
        to: [f64; 2],
        width: f64,
        color: [f64; 3],
    },
    /// A rectangle (x1, y1, x2, y2), its border `width` points wide in `color`, filled with
    /// `fill`; one of them at least.
    Rectangle {
        rect: [f64; 4],
        width: f64,
        color: Option<[f64; 3]>,
        fill: Option<[f64; 3]>,
    },
}

fn invalid(what: &'static str) -> Error {
    Error::Pdf(sealwax_core::Error::InvalidArgument { what })
}

fn finite(values: &[f64]) -> bool {
    values.iter().all(|v| v.is_finite())
}

fn color(color: [f64; 3]) -> Result<String> {
    if !color.iter().all(|c| (0.0..=1.0).contains(c)) {
        return Err(invalid("color"));
    }
    Ok(color.map(number).join(" "))
}

/// The page object and geometry of page `page_index`.
fn page(doc: &Document, page_index: usize) -> Result<(ObjId, Rect, sealwax_core::Rotation)> {
    let geometry = doc.geometry();
    match (doc.page_ids().get(page_index), geometry.get(page_index)) {
        (Some(Some(id)), Some(page)) => Ok((*id, page.crop_box, page.rotation)),
        _ => Err(invalid("page index")),
    }
}

/// What a call draws, as its shapes are written: the content of its form, the standard fonts its
/// text names (`/F0`, `/F1`... in that order), and the characters none of them could show.
#[derive(Default)]
struct Drawn {
    /// Bytes: text is in WinAnsiEncoding.
    content: Vec<u8>,
    fonts: Vec<&'static str>,
    /// The opacities text is painted at, each a graphics state (`/GS0`, `/GS1`... in that order).
    opacities: Vec<f64>,
    replaced: usize,
}

impl Drawn {
    /// The number `font` has in the form's resources: a new one when no text used it yet.
    fn font_index(&mut self, font: &'static str) -> usize {
        match self.fonts.iter().position(|f| *f == font) {
            Some(index) => index,
            None => {
                self.fonts.push(font);
                self.fonts.len() - 1
            }
        }
    }

    /// The operator that paints at `opacity`, with the space after it: none for an opaque paint.
    fn paint_through(&mut self, opacity: f64) -> Result<String> {
        if !(0.0..=1.0).contains(&opacity) {
            return Err(invalid("opacity"));
        }
        if opacity >= 1.0 {
            return Ok(String::new());
        }
        let known = self.opacities.iter().position(|o| *o == opacity);
        let index = known.unwrap_or_else(|| {
            self.opacities.push(opacity);
            self.opacities.len() - 1
        });
        Ok(format!("/GS{index} gs "))
    }

    fn text(
        &mut self,
        at: [f64; 2],
        text: &str,
        font: &str,
        size: f64,
        fill: [f64; 3],
        laid: Laid,
    ) -> Result<()> {
        let face = face(font).ok_or_else(|| invalid("font"))?;
        if !finite(&at) || !(size.is_finite() && size > 0.0 && size <= 1000.0) {
            return Err(invalid("text"));
        }
        if !laid.angle.is_finite() {
            return Err(invalid("angle"));
        }
        if laid.anchor != TextAnchor::Start && face.line_width(b"", size).is_none() {
            return Err(invalid("anchor of a font whose widths are not known"));
        }
        let index = self.font_index(face.name);
        let through = self.paint_through(laid.opacity)?;
        let _ = write!(
            self.content,
            "q {through}{} rg BT /F{index} {} Tf",
            color(fill)?,
            number(size)
        );
        for (line, content) in text.split('\n').enumerate() {
            let encoded = encode(content.trim_end_matches('\r'), &mut self.replaced);
            #[allow(clippy::cast_precision_loss)]
            let down = line as f64 * size * face.height;
            let width = face.line_width(&encoded, size).unwrap_or(0.0);
            let matrix = laid.matrix(at, down, width);
            let _ = write!(self.content, "\n{} Tm ", matrix.map(number).join(" "));
            self.content.extend_from_slice(&literal(&encoded));
            self.content.extend_from_slice(b" Tj");
        }
        self.content.extend_from_slice(b" ET Q\n");
        Ok(())
    }

    /// Write `shape` after what is drawn.
    fn shape(&mut self, shape: &Shape) -> Result<()> {
        match shape {
            Shape::Text {
                at,
                text,
                font,
                size,
                color,
                angle,
                opacity,
                anchor,
            } => {
                let laid = Laid {
                    angle: *angle,
                    opacity: *opacity,
                    anchor: *anchor,
                };
                self.text(*at, text, font, *size, *color, laid)
            }
            Shape::Line {
                from,
                to,
                width,
                color,
            } => self.line(*from, *to, *width, *color),
            Shape::Rectangle {
                rect,
                width,
                color,
                fill,
            } => self.rectangle(*rect, *width, *color, *fill),
        }
    }

    fn line(&mut self, from: [f64; 2], to: [f64; 2], width: f64, stroke: [f64; 3]) -> Result<()> {
        if !finite(&from) || !finite(&to) || !(width.is_finite() && width >= 0.0) {
            return Err(invalid("line"));
        }
        let _ = writeln!(
            self.content,
            "q {} w {} RG {} {} m {} {} l S Q",
            number(width),
            color(stroke)?,
            number(from[0]),
            number(from[1]),
            number(to[0]),
            number(to[1])
        );
        Ok(())
    }

    fn rectangle(
        &mut self,
        rect: [f64; 4],
        width: f64,
        stroke: Option<[f64; 3]>,
        fill: Option<[f64; 3]>,
    ) -> Result<()> {
        if !finite(&rect) || !(width.is_finite() && width >= 0.0) {
            return Err(invalid("rectangle"));
        }
        let (operator, mut colors) = match (stroke, fill) {
            (Some(_), Some(_)) => ("B", String::new()),
            (Some(_), None) => ("S", String::new()),
            (None, Some(_)) => ("f", String::new()),
            (None, None) => return Err(invalid("rectangle")),
        };
        if let Some(stroke) = stroke {
            let _ = write!(colors, "{} RG ", color(stroke)?);
        }
        if let Some(fill) = fill {
            let _ = write!(colors, "{} rg ", color(fill)?);
        }
        let _ = writeln!(
            self.content,
            "q {} w {colors}{} {} {} {} re {operator} Q",
            number(width),
            number(rect[0].min(rect[2])),
            number(rect[1].min(rect[3])),
            number((rect[2] - rect[0]).abs()),
            number((rect[3] - rect[1]).abs())
        );
        Ok(())
    }
}

/// The form XObject of what is `drawn`: it covers the page as it shows, and names the standard
/// fonts and the opacities in the order text used them.
fn shapes_form(drawn: Drawn, crop_box: Rect, rotation: sealwax_core::Rotation) -> Object {
    let mut font_resources = Dict::new();
    for (index, font) in drawn.fonts.iter().enumerate() {
        let mut dict = Dict::new();
        dict.insert("Type", Name::from("Font"));
        dict.insert("Subtype", Name::from("Type1"));
        dict.insert("BaseFont", Name::from(*font));
        dict.insert("Encoding", Name::from("WinAnsiEncoding"));
        font_resources.insert(format!("F{index}").as_str(), dict);
    }
    let mut resources = Dict::new();
    if !font_resources.is_empty() {
        resources.insert("Font", font_resources);
    }
    if !drawn.opacities.is_empty() {
        let mut states = Dict::new();
        for (index, opacity) in drawn.opacities.iter().enumerate() {
            states.insert(format!("GS{index}").as_str(), pdf::opacity_state(*opacity));
        }
        resources.insert("ExtGState", states);
    }
    // The form covers the page as it shows, in the units it is drawn in.
    let (width, height) = if rotation.degrees() % 180 == 90 {
        (crop_box.height(), crop_box.width())
    } else {
        (crop_box.width(), crop_box.height())
    };
    let mut dict = Dict::new();
    dict.insert("Type", Name::from("XObject"));
    dict.insert("Subtype", Name::from("Form"));
    dict.insert(
        "BBox",
        vec![0.0.into(), 0.0.into(), width.into(), height.into()],
    );
    dict.insert("Resources", resources);
    Object::Stream(Stream {
        dict,
        data: drawn.content,
    })
}

/// Draw `shapes` on page `page_index` (from 0), in order, after its content; returns the
/// characters of text the font cannot show, drawn as `?`.
///
/// # Errors
/// [`sealwax_core::Error::InvalidArgument`] for a page the document does not have, a value
/// that is not a number, a font that is not one of the standard fonts text is drawn in, a
/// size not between 0 and 1,000 points, a color component or an opacity not between 0 and 1, a
/// text anchored by its middle or its end in a font whose widths are not held (Times), a
/// negative width, a rectangle neither stroked nor filled; nothing is drawn then.
pub fn draw_shapes(doc: &mut Document, page_index: usize, shapes: &[Shape]) -> Result<usize> {
    let (page_id, crop_box, rotation) = page(doc, page_index)?;
    let mut drawn = Drawn::default();
    for shape in shapes {
        drawn.shape(shape)?;
    }
    let replaced = drawn.replaced;
    if drawn.content.is_empty() {
        return Ok(replaced);
    }
    let form = doc.add_object(shapes_form(drawn, crop_box, rotation))?;
    let placed = [Placed {
        xobject: form,
        matrix: shown_matrix(crop_box, rotation),
        alt: None,
    }];
    page::draw(doc, page_id, &placed, &mut pdf::HandedDown::default())?;
    Ok(replaced)
}

/// Add a link to `uri` over `rect` (x1, y1, x2, y2) on page `page_index` (from 0), without a
/// border.
///
/// # Errors
/// [`sealwax_core::Error::InvalidArgument`] for a page the document does not have, a rectangle
/// without area, or an empty address.
pub fn add_link(doc: &mut Document, page_index: usize, rect: [f64; 4], uri: &str) -> Result<()> {
    let (page_id, crop_box, rotation) = page(doc, page_index)?;
    let area = shown_to_user(rect, crop_box, rotation).ok_or_else(|| invalid("rectangle"))?;
    if uri.is_empty() {
        return Err(invalid("address"));
    }
    let mut action = Dict::new();
    action.insert("S", Name::from("URI"));
    action.insert("URI", Object::String(uri.as_bytes().to_vec()));
    let mut link = Dict::new();
    link.insert("Type", Name::from("Annot"));
    link.insert("Subtype", Name::from("Link"));
    link.insert(
        "Rect",
        vec![
            area.x1.into(),
            area.y1.into(),
            area.x2.into(),
            area.y2.into(),
        ],
    );
    link.insert("Border", vec![0.into(), 0.into(), 0.into()]);
    link.insert("F", 4);
    link.insert("P", page_id);
    link.insert("A", action);
    let link = doc.add_object(Object::Dict(link))?;
    annotate::add_to_page(doc, page_id, link)
}
