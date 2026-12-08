//! What sealwax may spend on one document.
//! Past these bounds an operation fails with [`Error::LimitExceeded`] or [`Error::Timeout`], the
//! same way each time for the same input, rather than exhaust the memory or the time of the
//! process that runs it.
//!
//! The bounds that hold whatever the time are checked before a page is interpreted (rendered,
//! tagged): every content stream drawing the page reads is walked once, and what drawing the page
//! costs is added up without drawing it, forms drawn ten times in forms drawn ten times included.
//! What the interpreter would build from a font, an image or a shading is bounded too.

use std::borrow::Cow;
use std::time::Duration;

use hayro_syntax::Filter;
use hayro_syntax::object::{Dict, Object, Stream};
use web_time::Instant;

use crate::decode::{Step, decoded, decoded_size};
use crate::error::{Error, Result};

mod drawn;
mod inline_images;
mod structure;
mod walker;

pub(crate) use structure::check_structure_streams;
pub(crate) use walker::Walker;

/// The most bytes one byte of `FlateDecode` data decodes to: a 258-byte match in under two bits.
const DEFLATE_RATIO: u64 = 1032;
/// The most bytes one byte of `LZWDecode` data decodes to: a 12-bit code for a string of up to
/// 3,838 bytes.
const LZW_RATIO: u64 = 2560;

/// Bounds on what an operation spends on a document. The defaults are far above what real
/// documents need, and far below what exhausts a worker: measured on 4,124 documents (dev and
/// public corpora, 16/11/2026), a content stream had at most 430,000 operators, a page cost at
/// most 480,000, a text operator showed at most 65,538 bytes, an image had at most 212 million
/// pixels and a mesh shading 72 KB.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct Limits {
    /// Operators in one content stream.
    pub max_operators: u64,
    /// Bytes one text-showing operator shows: the interpreter makes a glyph of each code.
    pub max_shown_bytes: u64,
    /// What drawing one page costs: its operators and the bytes it shows, with those of each
    /// form, tiling pattern, Type 3 glyph and annotation appearance it draws, counted each time it
    /// draws them.
    pub max_page_cost: u64,
    /// Pixels of one image, as its dictionary declares them, and as its own data do when it is
    /// decoded: a JPEG 2000 or JBIG2 image is decoded to the size they give it.
    pub max_image_pixels: u64,
    /// Decoded bytes of one mesh shading: the interpreter keeps a triangle for every few bytes.
    pub max_mesh_bytes: u64,
    /// Codes one range of a CID font's widths (`/W`, `/W2`) spans: the interpreter keeps a width
    /// for each.
    pub max_code_range: u64,
    /// Bytes one stream the interpreter reads may decode to: content, fonts, meshes. An image
    /// may decode to eight bytes a pixel when that is more. The interpreter decodes a stream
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
    /// area it paints, each time one is drawn, with what decoding an image takes. Estimated
    /// before anything is drawn: of the first pages of 1,118 public test documents at 200 pixels
    /// per inch, one takes 960 MB, the others 320 at most. A poster several metres wide, made of
    /// one image, can take more at a high scale: render it at a lower one, or raise this bound
    /// where the memory allows.
    pub max_render_bytes: u64,
    /// Bytes a packaged document (a DOCX) may unpack to, all its parts together, as its archive
    /// declares them: a layout reads its parts whole, and a few kilobytes of ZIP can unpack to
    /// gigabytes. The largest of 1,246 test documents unpacks to 29 MB.
    pub max_unpacked_bytes: u64,
    /// When to give up: an operation still running then fails with [`Error::Timeout`].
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
    /// No bound at all, no deadline: for documents sealwax can trust, and for measuring.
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

    /// Give up `after` from now.
    pub fn timeout(mut self, after: Duration) -> Self {
        self.deadline = Instant::now().checked_add(after);
        self
    }

    /// Check that `stream` decodes to at most [`Limits::max_stream_bytes`], at every stage of its
    /// filters, before anything decodes it whole: a stream whose filters cannot reach the bound
    /// is not decoded; another is decoded as a stream, without keeping its bytes, each stage
    /// stopped past the bound. An image filter last is bounded by the pixels its dictionary
    /// declares; anywhere else, the stream is refused.
    ///
    /// # Errors
    /// [`Error::LimitExceeded`].
    pub fn check_stream(&self, stream: &Stream<'_>) -> Result<()> {
        self.check_stream_within(stream, self.max_stream_bytes)
            .map(|_| ())
    }

    /// As [`Limits::check_stream`] with bound `at_most`; returns the bytes counted, if counted.
    fn check_stream_within(&self, stream: &Stream<'_>, at_most: u64) -> Result<Option<u64>> {
        let filters = stream.filters();
        let raw = stream.raw_data();
        let raw_len = u64::try_from(raw.len()).unwrap_or(u64::MAX);
        let mut bound = raw_len;
        for filter in &filters {
            bound = bound.saturating_mul(match filter {
                Filter::FlateDecode => DEFLATE_RATIO,
                Filter::LzwDecode => LZW_RATIO,
                Filter::RunLengthDecode => 64,
                Filter::Ascii85Decode => 4,
                // Images are bounded by their pixels.
                _ => 1,
            });
        }
        if bound <= at_most {
            return Ok(None);
        }
        match decoded_size(&raw, &steps(stream)?, at_most) {
            Some(counted) => Ok(Some(counted)),
            None => Err(exceeded("max_stream_bytes")),
        }
    }

    /// What the image filter of `stream`, its last, reads: its data, decoded by the filters
    /// before that one.
    ///
    /// # Errors
    /// [`Error::LimitExceeded`] when they decode to more than [`Limits::max_stream_bytes`], or
    /// when one has a predictor, which is not undone here.
    pub fn image_data<'a>(&self, stream: &Stream<'a>) -> Result<Cow<'a, [u8]>> {
        let raw = stream.raw_data();
        let steps = steps(stream)?;
        if steps.is_empty() {
            return Ok(raw);
        }
        if has_predictor(stream) {
            return Err(exceeded("max_stream_bytes"));
        }
        decoded(&raw, &steps, self.max_stream_bytes)
            .map(Cow::Owned)
            .ok_or(exceeded("max_stream_bytes"))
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
}

/// The filters of `stream` decoded here: all but an image filter at the end.
fn steps(stream: &Stream<'_>) -> Result<Vec<Step>> {
    let filters = stream.filters();
    let mut steps = Vec::with_capacity(filters.len());
    for (index, filter) in filters.iter().enumerate() {
        steps.push(match filter {
            Filter::FlateDecode => Step::Flate,
            Filter::LzwDecode => Step::Lzw {
                early_change: early_change(stream, index),
            },
            Filter::RunLengthDecode => Step::RunLength,
            Filter::Ascii85Decode => Step::Ascii85,
            Filter::AsciiHexDecode => Step::AsciiHex,
            // `raw_data` is already decrypted.
            Filter::Crypt if index == 0 => continue,
            // An image filter, last, decodes to the pixels of the image, bounded apart.
            // Elsewhere in a chain it is nothing sealwax can bound.
            _ if index + 1 == filters.len() => continue,
            _ => return Err(exceeded("max_stream_bytes")),
        });
    }
    Ok(steps)
}

/// Whether the parameters of any filter of `stream` have a predictor.
fn has_predictor(stream: &Stream<'_>) -> bool {
    let predicts = |parameters: &Dict<'_>| {
        parameters
            .get::<i64>(b"Predictor")
            .is_some_and(|predictor| predictor > 1)
    };
    [&b"DP"[..], b"DecodeParms"]
        .into_iter()
        .filter_map(|key| stream.dict().get::<Object<'_>>(key))
        .any(|parameters| match parameters {
            Object::Dict(parameters) => predicts(&parameters),
            Object::Array(all) => all.filter_iter::<Dict<'_>>().any(|p| predicts(&p)),
            _ => false,
        })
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

/// Whether the `LZWDecode` filter at `index` of `stream`'s filters widens its codes early, as
/// its `/EarlyChange` says (1, the default).
fn early_change(stream: &Stream<'_>, index: usize) -> bool {
    let dict = stream.dict();
    let parameters = match dict
        .get::<Object<'_>>(b"DecodeParms")
        .or_else(|| dict.get::<Object<'_>>(b"DP"))
    {
        Some(Object::Dict(parameters)) if index == 0 => Some(parameters),
        Some(Object::Array(all)) => all.iter::<Object<'_>>().nth(index).and_then(|p| match p {
            Object::Dict(parameters) => Some(parameters),
            _ => None,
        }),
        _ => None,
    };
    parameters
        .and_then(|p| p.get::<i64>(b"EarlyChange"))
        .is_none_or(|value| value != 0)
}

/// Where `part` ends in `data`, when it is a part of it (an operator without escapes is).
fn end_in(data: &[u8], part: &[u8]) -> Option<usize> {
    let start = (part.as_ptr() as usize).checked_sub(data.as_ptr() as usize)?;
    start
        .checked_add(part.len())
        .filter(|end| *end <= data.len())
}
