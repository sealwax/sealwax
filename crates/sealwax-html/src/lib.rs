//! Static HTML and CSS laid out by Umbruch, then written by sealwax-compose.
//!
//! HTML never supplies a base directory. Supply resources with data URIs. The engine
//! lays out the whole document synchronously. For untrusted input use a process with
//! memory and time limits, such as the Python package's `sealwax.isolated`.

mod graphics;
mod images;
mod navigation;
mod scene;
mod text;

use std::collections::BTreeMap;
use std::panic::catch_unwind;

use sealwax_compose::{Composed, Composition};
use sealwax_core::{Error, Limits, Result};
use umbruch::{Document, DocumentKind, Engine, EngineConfig, PixelLength};

/// Style sheet applied before the document's own rules.
#[derive(Debug, Clone, Default)]
pub struct HtmlOptions {
    css: String,
}

impl HtmlOptions {
    /// Additional CSS, for example `@page { size: A4; margin: 1cm }`.
    #[must_use]
    pub fn css(mut self, css: impl Into<String>) -> Self {
        self.css = css.into();
        self
    }
}

/// What the converter could write, and what was lost.
#[derive(Debug)]
#[non_exhaustive]
pub struct Converted {
    /// A PDF document and the counts of what composition itself left out.
    pub composed: Composed,
    /// Unsupported drawing operations, links and external resources, counted by kind.
    pub not_described: BTreeMap<&'static str, usize>,
    /// Whether layout could not find glyphs for some characters.
    pub missing_glyphs: bool,
}

/// Convert a UTF-8 document or fragment. CSS pixels are 1/96 inch. JavaScript never runs.
/// The input byte limit covers HTML and the additional style sheet together. The deadline
/// is checked on either side of layout, during translation and during composition.
///
/// ```
/// use sealwax_core::{Limits, SaveOptions};
/// use sealwax_html::{HtmlOptions, html_to_pdf};
///
/// let options = HtmlOptions::default().css("@page { size: A4 }");
/// let pdf = html_to_pdf("<h1>Report</h1>", &options, &Limits::default())?;
/// let bytes = pdf.composed.document.save(&SaveOptions::default())?;
/// assert!(bytes.starts_with(b"%PDF"));
/// # Ok::<(), sealwax_core::Error>(())
/// ```
///
/// # Errors
/// An invalid argument when layout fails, a limit error when a bound is exceeded, or a
/// PDF error from composition. Diagnostics never contain text from the document.
pub fn html_to_pdf(html: &str, options: &HtmlOptions, limits: &Limits) -> Result<Converted> {
    limits.check_time()?;
    if html.len().saturating_add(options.css.len()) as u64 > limits.max_unpacked_bytes {
        return Err(Error::LimitExceeded {
            what: "max_unpacked_bytes",
        });
    }
    // The engine may panic while parsing, laying out, or painting. Discard its diagnostics:
    // they may contain text, URLs or font names taken from the input.
    let (composition, report) =
        catch_unwind(|| layout(html, options, limits)).map_err(|_| layout_error())??;
    let composed = sealwax_compose::compose(&composition, limits).map_err(|err| match err {
        sealwax_compose::Error::Pdf(pdf) => pdf,
        _ => layout_error(),
    })?;
    Ok(Converted {
        composed,
        not_described: report.counts,
        missing_glyphs: report.missing_glyphs,
    })
}

fn layout(html: &str, options: &HtmlOptions, limits: &Limits) -> Result<(Composition, Report)> {
    // Font and filesystem settings are process-wide in Umbruch. Keep them constant.
    // A fresh engine gives each call its own style sheet, even on concurrent calls.
    let engine = Engine::new(EngineConfig::default()).map_err(|_| layout_error())?;
    engine.set_stylesheet(&options.css, None);
    let document = Document::new(html, DocumentKind::Html);
    let layout = engine
        .layout(&document, &Default::default())
        .map_err(|_| layout_error())?;
    limits.check_time()?;
    let mut report = Report {
        missing_glyphs: layout.missing_glyphs_report().is_some(),
        ..Default::default()
    };
    // Use the parsed DOM so that comments, script text and escaped attributes are handled
    // exactly as in layout. Never include the references themselves in diagnostics.
    let external = layout.query(
        r#"img[src]:not([src^="data:" i]), link[rel~="stylesheet" i][href]:not([href^="data:" i])"#,
        &Default::default(),
    ).map_err(|_| layout_error())?;
    if !external.is_empty() {
        report.counts.insert("external resource", external.len());
    }
    let mut pages = layout.into_print_pages();
    let mut result = Composition::default();
    scene::paint(&mut pages, &mut result, &mut report, limits)?;
    navigation::add(&pages, &mut result, &mut report, limits)?;
    Ok((result, report))
}

#[derive(Default)]
struct Report {
    counts: BTreeMap<&'static str, usize>,
    missing_glyphs: bool,
}

impl Report {
    fn count(&mut self, kind: &'static str) {
        *self.counts.entry(kind).or_default() += 1;
    }
}

fn layout_error() -> Error {
    Error::InvalidArgument {
        what: "HTML layout",
    }
}

const PT: f64 = 72.0 / 96.0;

fn points(px: PixelLength) -> f64 {
    f64::from(px.to_px()) * PT
}
