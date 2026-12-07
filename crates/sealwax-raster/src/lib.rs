//! PDF pages rendered to images: one page to a colour PNG ([`render_png`]), or every page to the
//! grayscale PDF a fax sends ([`grayscale`]).
//!
//! Each page is rendered whole (what a reader shows: text, images in any colour space, shadings,
//! annotations, flattened first) to one 8-bit gray image, and the output has one page per image,
//! of the page's size in points. Rendering is hayro's: against PDFium at 100 dpi, gray levels
//! averaged over 4 x 4 pixels differ by about one level at the median, the same ink, glyphs drawn
//! a little differently.

mod cache;
mod memory;

use std::io::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};

use flate2::Compression;
use flate2::write::ZlibEncoder;
use hayro::hayro_interpret::{InterpreterSettings, TransformExt as _};
use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::page::Page;
use hayro::kurbo::Affine;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{PixmapSettings, RenderSettings, render as render_page, render_into};
use sealwax_core::{
    Dict, Document, Limits, Name, Object, OpenOptions, PageGeometry, Rect, SaveOptions, Stream,
};

use cache::Caches;

pub use cache::release_cache;

/// The fine resolution of a fax.
pub const DEFAULT_DPI: f32 = 200.0;
/// The longest side of a rendered page, in pixels: 17 inches (tabloid) at 200 dpi. A larger
/// page is rendered at a lower resolution.
pub const MAX_SIDE_PX: f32 = 3400.0;

/// How far past a whole number of pixels a side may reach and not take one more.
const PIXEL_TOLERANCE: f64 = 1e-3;

/// Everything that can go wrong.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Reading, flattening or writing the document failed.
    #[error(transparent)]
    Pdf(#[from] sealwax_core::Error),
    #[error(transparent)]
    Annots(#[from] sealwax_annots::Error),
    /// The renderer cannot read the flattened document.
    #[error("PDF cannot be rendered")]
    Unrenderable,
}

/// Result type of this crate.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// How to render a page ([`render`]).
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct RenderOptions {
    /// Pixels per point: 150 / 72 for 150 dpi.
    pub scale: f64,
    /// Quarter turns clockwise (counterclockwise when negative) added to the page's rotation:
    /// the image is the page as it would show turned so.
    pub quarter_turns: i32,
    /// The part of the page's image to render, when not all of it: a tile of a page shown larger
    /// than the screen.
    pub clip: Option<Clip>,
}

/// A part of a page's image ([`RenderOptions::clip`]), in pixels of the image of the whole page
/// at the scale, turned as asked: origin at its top-left corner, x to the right, y down. Its
/// pixels are those of the same part of the whole page's image, exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clip {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Clip {
    /// Its left and top, its width and height, when it is within an image of `columns` x `rows`.
    fn within(self, (columns, rows): (f64, f64)) -> sealwax_core::Result<(f64, f64, f64, f64)> {
        let [x, y, width, height] = [self.x, self.y, self.width, self.height].map(f64::from);
        let within = width > 0.0 && height > 0.0 && x + width <= columns && y + height <= rows;
        within
            .then_some((x, y, width, height))
            .ok_or(sealwax_core::Error::InvalidArgument { what: "clip" })
    }
}

impl RenderOptions {
    /// At `scale` pixels per point, not turned, the whole page.
    #[must_use]
    pub fn new(scale: f64) -> Self {
        Self {
            scale,
            quarter_turns: 0,
            clip: None,
        }
    }

    /// Only `clip` of the page's image.
    #[must_use]
    pub fn clip(mut self, clip: Clip) -> Self {
        self.clip = Some(clip);
        self
    }

    /// Turned `quarter_turns` more quarter turns clockwise.
    #[must_use]
    pub fn quarter_turns(mut self, quarter_turns: i32) -> Self {
        self.quarter_turns = quarter_turns;
        self
    }
}

/// A rendered page: `pixels` holds its `width` x `height` pixels, row by row from the top, four
/// bytes each (red, green, blue, alpha), opaque over white: what a canvas's `ImageData` takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Raster {
    /// In pixels.
    pub width: u32,
    /// In pixels.
    pub height: u32,
    /// RGBA, 8 bits each.
    pub pixels: Vec<u8>,
}

impl Raster {
    /// The image as a PNG, 8-bit RGB.
    ///
    /// # Errors
    /// [`Error::Unrenderable`] when it cannot be encoded.
    pub fn png(&self) -> Result<Vec<u8>> {
        let rgb: Vec<u8> = self
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|[r, g, b, _]| [*r, *g, *b])
            .collect();
        png_rgb(&rgb, self.width, self.height)
    }
}

/// Page `page_index` (from 0) rendered as a reader shows it (its annotations and the fields'
/// values included, the document left as it is), turned as `options` say, to RGBA pixels over
/// white. The image covers the page's crop box as shown (rotated), at `options.scale` pixels per
/// point: its sides are the rotated crop box's, times the scale, rounded up as MuPDF and PDFium
/// size their images (a thousandth of a pixel over a whole number does not count), and the page
/// is drawn at that scale exactly. The user unit is not applied, as PDF readers render.
///
/// `cancelled` is asked between the steps of the work (reading the page, interpreting it,
/// drawing it): once it answers `true`, the rendering stops and returns `None`, nothing drawn.
///
/// A modified document (a field filled) is rendered as it stands: saved and read again once,
/// until it changes again ([`Document::reopened_if_modified`]).
///
/// What the renderer parsed and drew (fonts, glyphs) is kept for the next render of the same
/// document on the same thread, until [`release_cache`] or a render of another document: a page
/// rendered again, at another scale or in parts, is faster.
///
/// With [`RenderOptions::clip`], the image is that part of the page's image alone, its pixels
/// those of the whole page's image there; the page is interpreted whole all the same, the
/// drawing outside the part skipped.
///
/// # Errors
/// [`sealwax_core::Error::InvalidArgument`] for a page the document does not have, a scale
/// that is not a positive number, or a clip that is empty or not within the page's image;
/// [`sealwax_core::Error::LimitExceeded`] naming `max_render_pixels` for an image (the clip's,
/// when there is one) larger than [`sealwax_core::Limits::max_render_pixels`] (or with a side past
/// 65,535 pixels), `max_render_bytes` for a page that takes more than
/// [`sealwax_core::Limits::max_render_bytes`] to draw so, `max_page_cost` for one whose patterns
/// repeat what they draw more times than that, or the bound of [`Document::check_page`] the page
/// passes;
/// [`sealwax_core::Error::Timeout`] past the deadline; [`Error::Unrenderable`] when the renderer
/// fails.
pub fn render(
    doc: &Document,
    page_index: usize,
    options: &RenderOptions,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<Raster>> {
    let scale = options.scale;
    if !(scale.is_finite() && scale > 0.0) {
        return Err(sealwax_core::Error::InvalidArgument { what: "scale" }.into());
    }
    if cancelled() {
        return Ok(None);
    }
    let reopened = doc.reopened_if_modified()?;
    let doc = reopened.as_deref().unwrap_or(doc);
    // The renderer has no bounds of its own.
    doc.check_page(page_index)?;
    let pages = doc.hayro().pages();
    let page = pages
        .get(page_index)
        .ok_or(sealwax_core::Error::InvalidArgument { what: "page index" })?;
    let frame = Frame::new(page.render_dimensions(), options, doc.limits())?;
    if cancelled() {
        return Ok(None);
    }
    // The page as hayro read it for the cache kept: the same document, so the same page.
    let drawn = cache::draw(doc, frame.pixels(), |pdf, caches| {
        match pdf.pages().get(page_index) {
            Some(page) => frame.draw(page, caches, doc.limits(), cancelled),
            None => Ok(None),
        }
    })
    // A panic of the renderer is an error of this page, not of the process.
    .map_err(|_| Error::Unrenderable)??;
    doc.check_time()?;
    Ok(drawn.map(|pixmap| Raster {
        width: u32::from(frame.columns),
        height: u32::from(frame.rows),
        pixels: opaque_rgba(pixmap.data_as_u8_slice()),
    }))
}

/// The image a render makes of a page.
struct Frame {
    columns: u16,
    rows: u16,
    /// From the page as shown, in points, to the image.
    transform: Affine,
}

impl Frame {
    /// The image `options` ask of a page that shows `width` x `height` points.
    fn new(
        (width, height): (f32, f32),
        options: &RenderOptions,
        limits: &Limits,
    ) -> sealwax_core::Result<Self> {
        let turns = options.quarter_turns.rem_euclid(4);
        let (width, height) = if turns % 2 == 1 {
            (height, width)
        } else {
            (width, height)
        };
        let (width, height) = (f64::from(width), f64::from(height));
        let pixels = |points: f64| (points * options.scale - PIXEL_TOLERANCE).ceil().max(1.0);
        let page = (pixels(width), pixels(height));
        let (left, top, columns, rows) = match options.clip {
            Some(clip) => clip.within(page)?,
            None => (0.0, 0.0, page.0, page.1),
        };
        let side = |pixels: f64| -> Option<u16> {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            (pixels <= f64::from(u16::MAX)).then_some(pixels as u16)
        };
        // The page as shown, then turned in its own points: the quarter turns a `/Rotate` adds.
        let turned = match turns {
            1 => Affine::new([0.0, 1.0, -1.0, 0.0, width, 0.0]),
            2 => Affine::new([-1.0, 0.0, 0.0, -1.0, width, height]),
            3 => Affine::new([0.0, -1.0, 1.0, 0.0, 0.0, height]),
            _ => Affine::IDENTITY,
        };
        side(columns)
            .zip(side(rows))
            .map(|(columns, rows)| Self {
                columns,
                rows,
                // A clip moves the page by whole pixels: each pixel's coverage stays what it is
                // in the whole page's image.
                transform: Affine::translate((-left, -top)) * Affine::scale(options.scale) * turned,
            })
            .filter(|frame| frame.pixels() <= limits.max_render_pixels)
            .ok_or(sealwax_core::Error::LimitExceeded {
                what: "max_render_pixels",
            })
    }

    fn pixels(&self) -> u64 {
        u64::from(self.columns) * u64::from(self.rows)
    }

    /// `page` drawn over white; `None` once `cancelled`.
    fn draw<'a>(
        &self,
        page: &'a Page<'a>,
        caches: &Caches<'a>,
        limits: &Limits,
        cancelled: &dyn Fn() -> bool,
    ) -> sealwax_core::Result<Option<Pixmap>> {
        let size = (self.columns, self.rows);
        let transform = self.transform * page.initial_transform(true).to_kurbo();
        memory::check(page, &caches.meter, transform, size, limits)?;
        if cancelled() {
            return Ok(None);
        }
        let mut context = RenderContext::new(self.columns, self.rows);
        render_into(
            page,
            &caches.renderer,
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            &mut context,
            transform,
        );
        context.flush();
        if cancelled() {
            return Ok(None);
        }
        let mut pixmap = Pixmap::new(self.columns, self.rows);
        context.render_with(
            &mut pixmap,
            &mut Resources::default(),
            RasterizerSettings {
                target_init: TargetInit::Clear(WHITE),
                ..RasterizerSettings::default()
            },
        );
        Ok(Some(pixmap))
    }
}

/// Page `page_index` (from 0) rendered at `scale` pixels per point, as [`render`] renders it, to
/// a PNG image, 8-bit RGB.
///
/// # Errors
/// As [`render`].
pub fn render_png(doc: &Document, page_index: usize, scale: f64) -> Result<Vec<u8>> {
    let options = RenderOptions::new(scale);
    match render(doc, page_index, &options, &|| false)? {
        Some(raster) => raster.png(),
        None => Err(Error::Unrenderable),
    }
}

/// Premultiplied RGBA pixels over white, as opaque RGBA.
fn opaque_rgba(rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len());
    for [r, g, b, a] in rgba.as_chunks::<4>().0 {
        let paper = 255 - a;
        out.extend_from_slice(&[
            r.saturating_add(paper),
            g.saturating_add(paper),
            b.saturating_add(paper),
            255,
        ]);
    }
    out
}

fn png_rgb(rgb: &[u8], width: u32, height: u32) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(rgb))
        .map_err(|_| Error::Unrenderable)?;
    Ok(out)
}

/// Every page of `data` rendered to one gray image at `dpi` (lower for a page whose longest side
/// would pass [`MAX_SIDE_PX`]), in a new PDF of as many pages, each of the size the page shows
/// (its crop box, rotated, in points, times its user unit). Pages are rendered one at a time.
///
/// # Errors
/// As [`Document::open`] for `data` (a password-protected PDF is refused), as
/// [`Document::check_pages`] (the options' limits), as [`sealwax_annots::flatten`], as [`render`]
/// for a page past `max_render_pixels`, `max_render_bytes` or `max_page_cost` once rendered, and
/// [`Error::Unrenderable`], also when the renderer fails on a page. Past the limits' deadline,
/// [`sealwax_core::Error::Timeout`].
pub fn grayscale(data: &[u8], dpi: f32, options: &OpenOptions) -> Result<Vec<u8>> {
    if !(dpi.is_finite() && dpi > 0.0) {
        return Err(sealwax_core::Error::InvalidArgument { what: "dpi" }.into());
    }
    let mut doc = Document::open(data.to_vec(), options)?;
    // The renderer has no bounds of its own.
    doc.check_pages()?;
    let geometry = doc.geometry();
    sealwax_annots::flatten(&mut doc)?;
    let flattened = doc.save(&SaveOptions::default())?;
    let pdf = Pdf::new(flattened).map_err(|_| Error::Unrenderable)?;
    if pdf.pages().len() != geometry.len() {
        return Err(Error::Unrenderable);
    }
    let mut out = Document::empty_with(*doc.limits())?;
    let caches = Caches::default();
    for (page, page_geometry) in pdf.pages().iter().zip(&geometry) {
        doc.check_time()?;
        let (settings, page_dpi) = gray_scale(page_geometry, dpi);
        let pixmap = draw_gray(page, &caches, &settings, doc.limits())?;
        push_gray(&mut out, &pixmap, page_dpi)?;
    }
    Ok(out.save(&SaveOptions::default())?)
}

/// The scale a page is rendered at for `dpi`, and its resolution: lower for a page whose longest
/// side would pass [`MAX_SIDE_PX`].
fn gray_scale(page: &PageGeometry, dpi: f32) -> (PixmapSettings, f32) {
    let crop = page.crop_box;
    let unit = if page.user_unit > 0.0 {
        page.user_unit
    } else {
        1.0
    };
    #[allow(clippy::cast_possible_truncation)]
    let longest = (crop.width().max(crop.height()) * unit) as f32;
    let page_dpi = if longest > 0.0 {
        dpi.min(MAX_SIDE_PX * 72.0 / longest)
    } else {
        dpi
    };
    // The page as shown (rotated), in whole pixels as PDF SDKs size their bitmaps (the integer
    // part, in double precision); hayro computes in single precision, which loses a column
    // (612 points at 200 dpi are 1,699.99998 pixels there).
    let (shown_width, shown_height) = match page.rotation.degrees() {
        90 | 270 => (crop.height(), crop.width()),
        _ => (crop.width(), crop.height()),
    };
    let scale = f64::from(page_dpi) * unit / 72.0;
    let axis = |points: f64| -> f32 {
        if points.is_nan() || points <= 0.0 {
            #[allow(clippy::cast_possible_truncation)]
            return scale as f32;
        }
        let pixels = (points * scale + 1e-6).floor().max(1.0);
        #[allow(clippy::cast_possible_truncation)]
        let factor = ((pixels + 0.01) / points) as f32;
        factor
    };
    let settings = PixmapSettings {
        x_scale: axis(shown_width),
        y_scale: axis(shown_height),
        ..PixmapSettings::default()
    };
    (settings, page_dpi)
}

/// `page` drawn at the scale `settings` say, within `limits`.
fn draw_gray<'a>(
    page: &'a Page<'a>,
    caches: &Caches<'a>,
    settings: &PixmapSettings,
    limits: &Limits,
) -> Result<Pixmap> {
    // Use the dimensions of the actual raster allocation, including the renderer's rounding.
    let (width, height) = page.render_dimensions();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let size = (
        (width * settings.x_scale) as u16,
        (height * settings.y_scale) as u16,
    );
    if u64::from(size.0) * u64::from(size.1) > limits.max_render_pixels {
        return Err(sealwax_core::Error::LimitExceeded {
            what: "max_render_pixels",
        }
        .into());
    }
    let transform =
        Affine::scale_non_uniform(f64::from(settings.x_scale), f64::from(settings.y_scale))
            * page.initial_transform(true).to_kurbo();
    // A panic of the renderer is an error of this page, not of the process.
    let drawn = catch_unwind(AssertUnwindSafe(|| {
        memory::check(page, &caches.meter, transform, size, limits)?;
        Ok::<_, sealwax_core::Error>(render_page(
            page,
            &caches.renderer,
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            settings,
        ))
    }))
    .map_err(|_| Error::Unrenderable)?;
    Ok(drawn?)
}

/// Add a page that shows `pixmap` in gray, at `dpi`, to `out`.
fn push_gray(out: &mut Document, pixmap: &Pixmap, dpi: f32) -> Result<()> {
    let (width, height) = (pixmap.width(), pixmap.height());
    let gray = luminance(pixmap.data_as_u8_slice());
    let image = out.add_object(gray_image(&gray, width, height))?;
    let size = |pixels: u16| f64::from(pixels) * 72.0 / f64::from(dpi);
    let (page_width, page_height) = (size(width), size(height));
    let content = format!(
        "q {} 0 0 {} 0 0 cm /Im0 Do Q",
        number(page_width),
        number(page_height)
    );
    let contents = out.add_object(flate(Dict::new(), content.as_bytes()))?;
    let mut xobjects = Dict::new();
    xobjects.insert("Im0", Object::Ref(image));
    let mut resources = Dict::new();
    resources.insert("XObject", xobjects);
    let mut new_page = Dict::new();
    new_page.insert("Resources", resources);
    new_page.insert("Contents", Object::Ref(contents));
    out.push_page(
        new_page,
        Rect::from_corners(0.0, 0.0, page_width, page_height),
    )?;
    Ok(())
}

/// The luminance (ITU-R BT.601) of premultiplied RGBA pixels, over white.
fn luminance(rgba: &[u8]) -> Vec<u8> {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .map(|[r, g, b, a]| {
            let paper = 255.0 - f32::from(*a);
            let gray = 0.299 * (f32::from(*r) + paper)
                + 0.587 * (f32::from(*g) + paper)
                + 0.114 * (f32::from(*b) + paper);
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let gray = gray.round().clamp(0.0, 255.0) as u8;
            gray
        })
        .collect()
}

fn gray_image(samples: &[u8], width: u16, height: u16) -> Object {
    let mut dict = Dict::new();
    dict.insert("Type", Name::from("XObject"));
    dict.insert("Subtype", Name::from("Image"));
    dict.insert("Width", i64::from(width));
    dict.insert("Height", i64::from(height));
    dict.insert("ColorSpace", Name::from("DeviceGray"));
    dict.insert("BitsPerComponent", 8i64);
    flate(dict, samples)
}

fn flate(mut dict: Dict, data: &[u8]) -> Object {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    let compressed = encoder
        .write_all(data)
        .and_then(|()| encoder.finish())
        .unwrap_or_default();
    if compressed.is_empty() && !data.is_empty() {
        return Object::Stream(Stream {
            dict,
            data: data.to_vec(),
        });
    }
    dict.insert("Filter", Name::from("FlateDecode"));
    Object::Stream(Stream {
        dict,
        data: compressed,
    })
}

/// A number in a content stream: at most four decimals, no trailing zero.
fn number(value: f64) -> String {
    let text = format!("{value:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text.is_empty() || text == "-0" {
        "0".to_owned()
    } else {
        text.to_owned()
    }
}
