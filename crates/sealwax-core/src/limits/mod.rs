//! What sealwax may spend on one document.
//! Past these bounds an operation fails with [`Error::LimitExceeded`] or [`Error::Timeout`], the
//! same way each time for the same input, rather than exhaust the memory or the time of the
//! process that runs it.
//!
//! The bounds that hold whatever the time are checked before a page is interpreted (rendered,
//! tagged): every content stream drawing the page reads is walked once, and what drawing the page
//! costs is added up without drawing it, forms drawn ten times in forms drawn ten times included.
//! What the interpreter would build from a font, an image or a shading is bounded too.

use std::time::Duration;

use web_time::Instant;

use crate::error::{Error, Result};

mod aside;
mod cross_reference;
mod drawn;
mod fonts;
mod forms;
mod glyphs;
mod inline_images;
mod members;
mod named;
mod opening;
mod operands;
mod page_tree;
mod painted;
mod reached;
mod repair;
mod sound;
mod spaces;
mod streams;
mod structure;
mod text;
mod trailers;
mod walker;
mod work;

pub(crate) use cross_reference::last_section;
pub(crate) use drawn::{Drawn, GLYPHS};
pub(crate) use opening::check_opening;
pub(crate) use repair::last_trailer;
pub(crate) use walker::Walker;

/// Bounds on what an operation spends on a document. The defaults are far above what real
/// documents need, and far below what exhausts a worker: measured on 4,124 documents (dev and
/// public corpora, 16/11/2026), a content stream had at most 430,000 operators, a page cost at
/// most 480,000, a text operator showed at most 65,538 bytes, an image had at most 212 million
/// pixels and a mesh shading 72 KB. With what reading costs, counted since, a page of the public
/// ones costs at most 531,000.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct Limits {
    /// Operators in one content stream.
    pub max_operators: u64,
    /// Bytes one text-showing operator shows: the interpreter makes a glyph of each code.
    pub max_shown_bytes: u64,
    /// What drawing one page costs: its operators and the bytes it shows, with those of each
    /// form, tiling pattern, Type 3 glyph and annotation appearance it draws, counted each time it
    /// draws them. Reading a content, and what it names, counts too, one for 64 bytes; to render
    /// the page, so do decoding its images, each time one is drawn, and cutting its dashed lines.
    pub max_page_cost: u64,
    /// Pixels of one image, as its dictionary declares them, and as its own data do when it is
    /// decoded: a JPEG 2000 or JBIG2 image is decoded to the size they give it. All the regions a
    /// JBIG2 image is made of count, as each is decoded.
    pub max_image_pixels: u64,
    /// Decoded bytes of one mesh shading: the interpreter keeps a triangle for every few bytes.
    pub max_mesh_bytes: u64,
    /// Codes one range of a CID font's widths (`/W`, `/W2`) spans: the interpreter keeps a width
    /// for each.
    pub max_code_range: u64,
    /// Bytes one stream the interpreter reads may decode to: content (the streams of a page
    /// together), fonts, meshes, colour profiles, functions. An image may decode to eight bytes a
    /// pixel when that is more. The interpreter decodes a stream
    /// whole, and a few kilobytes of `FlateDecode` can decode to gigabytes.
    pub max_stream_bytes: u64,
    /// The shortest period of a dash pattern, in user space units: stroking draws one segment
    /// per period, a hundred million for a page-long line with a period of 10⁻⁵.
    pub min_dash_period: f64,
    /// Annotations on one page: flattening draws each, and a page can list one annotation a
    /// million times in a few megabytes.
    pub max_annotations: u64,
    /// Pixels of one page rendered to an image: the renderer holds four bytes for each. An A0
    /// poster at 150 pixels per inch has 35 million.
    pub max_render_pixels: u64,
    /// Bytes the renderer holds at once to draw a page, or the part of it asked for, besides its
    /// image: the pixels of every image, at the size it shows, and of every pattern, over the
    /// area it paints, each time one is drawn, with what decoding an image takes, and the dashes
    /// of a dashed line, all of which are cut, on the page or off it. Estimated
    /// before anything is drawn: of the first pages of 1,118 public test documents at 200 pixels
    /// per inch, one takes 960 MB, the others 320 at most. A poster several metres wide, made of
    /// one image, can take more at a high scale: render it at a lower one, or raise this bound
    /// where the memory allows. Bounds too what decoding an image takes to extract it, or to
    /// redact a part of it.
    pub max_render_bytes: u64,
    /// Bytes a packaged document (a DOCX) may unpack to, all its parts together, as its archive
    /// declares them: a layout reads its parts whole, and a few kilobytes of ZIP can unpack to
    /// gigabytes. The largest of 1,246 test documents unpacks to 29 MB.
    pub max_unpacked_bytes: u64,
    /// When to give up: an operation still running then fails with [`Error::Timeout`]. Reading a
    /// page stops there, but for an image being decoded. Rendering one does not once it has
    /// started: it does not start when reading the page shows too little time is left. Where a
    /// panic ends the program, as in a browser, the deadline is looked at between pages only.
    pub deadline: Option<Instant>,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_operators: 10_000_000,
            max_shown_bytes: 1 << 20,
            max_page_cost: 20_000_000,
            max_image_pixels: 1 << 28,
            max_mesh_bytes: 16 << 20,
            max_code_range: 1 << 16,
            max_stream_bytes: 256 << 20,
            min_dash_period: 1e-3,
            max_annotations: 50_000,
            max_render_pixels: 50_000_000,
            max_render_bytes: 1 << 30,
            max_unpacked_bytes: 512 << 20,
            deadline: None,
        }
    }
}

impl Limits {
    /// No bound at all, no deadline: for documents sealwax can trust, and for measuring. What
    /// opening a document decodes is not looked at first when [`Limits::max_stream_bytes`] is
    /// `u64::MAX`, as here.
    pub fn unbounded() -> Self {
        Self {
            max_operators: u64::MAX,
            max_shown_bytes: u64::MAX,
            max_page_cost: u64::MAX,
            max_image_pixels: u64::MAX,
            max_mesh_bytes: u64::MAX,
            max_code_range: u64::MAX,
            max_stream_bytes: u64::MAX,
            min_dash_period: 0.0,
            max_annotations: u64::MAX,
            max_render_pixels: u64::MAX,
            max_render_bytes: u64::MAX,
            max_unpacked_bytes: u64::MAX,
            deadline: None,
        }
    }

    /// Whether what opening a document takes is bounded ([`Limits::unbounded`]).
    pub(crate) fn bound_opening(&self) -> bool {
        self.max_stream_bytes != u64::MAX
    }

    /// Give up `after` from now.
    pub fn timeout(mut self, after: Duration) -> Self {
        self.deadline = Instant::now().checked_add(after);
        self
    }

    pub(crate) fn external_call<T>(&mut self, call: impl FnOnce() -> T) -> T {
        let Some(deadline) = self.deadline else {
            return call();
        };
        let start = Instant::now();
        let value = call();
        self.deadline = deadline.checked_add(start.elapsed()).or(Some(deadline));
        value
    }

    /// [`Error::Timeout`] once the deadline has passed.
    ///
    /// # Errors
    /// [`Error::Timeout`].
    pub fn check_time(&self) -> Result<()> {
        match self.deadline {
            Some(deadline) if Instant::now() >= deadline => Err(Error::Timeout),
            _ => Ok(()),
        }
    }

    /// [`Error::Timeout`] when the deadline comes before `needed` has passed.
    ///
    /// # Errors
    /// [`Error::Timeout`].
    #[doc(hidden)]
    pub fn check_time_for(&self, needed: Duration) -> Result<()> {
        match self.deadline {
            Some(deadline) if deadline.saturating_duration_since(Instant::now()) < needed => {
                Err(Error::Timeout)
            }
            _ => self.check_time(),
        }
    }
}

/// The most interpreting pages spends on each bound of [`Limits`] but time: what calibrates them.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct Peaks {
    /// Operators in a content stream.
    pub operators: u64,
    /// Bytes a text operator showed.
    pub shown_bytes: u64,
    /// What drawing a page cost.
    pub page_cost: u64,
    /// Pixels of an image.
    pub image_pixels: u64,
    /// Decoded bytes of a mesh shading.
    pub mesh_bytes: u64,
    /// Codes a range of CID font widths spanned.
    pub code_range: u64,
    /// Bytes a stream decoded to, among those counted or decoded.
    pub stream_bytes: u64,
    /// The shortest dash period set, if any.
    pub dash_period: Option<f64>,
    /// Annotations on a page.
    pub annotations: u64,
}

fn exceeded(what: &'static str) -> Error {
    Error::LimitExceeded { what }
}

/// Where `part` ends in `data`, when it is a part of it (an operator without escapes is).
fn end_in(data: &[u8], part: &[u8]) -> Option<usize> {
    let start = (part.as_ptr() as usize).checked_sub(data.as_ptr() as usize)?;
    start
        .checked_add(part.len())
        .filter(|end| *end <= data.len())
}
