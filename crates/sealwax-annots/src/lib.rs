//! XFDF applied to PDF documents, and annotations flattened into their pages.
//!
//! - [`apply_xfdf`] draws the pictures, texts and drawings of the XFDF a signing page exports
//!   into the pages, after flattening what the document had. Fails closed: an annotation it
//!   cannot draw refuses the whole XFDF, before any page changes. `<delete>` is read but never applied: a
//!   signing page only deletes its own placeholders, and a signer must not take an annotation of
//!   the original PDF out of the signed one.
//!   [`apply_xfdf_described`] gives each picture an alternate description (whose signature it
//!   is: the XFDF names no one, its caller knows), which PDF/A level a makes the alternate text
//!   of the picture's figure. [`apply_xfdf_with`] takes [`ApplyOptions`]: the document's own
//!   annotations flattened, kept as they are, or taken out, and says which pages changed.
//! - [`stamp_images`] draws pictures at rectangles of the signing page's frame (`position_metadata`),
//!   each with its description if it has one.
//! - [`flatten`] paints every annotation into its page; links stay.

mod accept;
mod acroform;
mod annotate;
mod apply;
mod create;
mod default_appearance;
mod draw;
mod drawing;
mod edit;
mod fields;
mod fill;
mod flatten;
mod font;
mod generate;
mod image;
mod jpeg;
mod page;
mod pdf;
mod photos;
mod place;
mod redactions;
mod signatures;
mod stamp;
mod template;
mod text;
mod text_layout;
mod widget;
pub mod xfdf;

use sealwax_core::Document;

pub use annotate::{AnnotationKind, NewAnnotation, add_annotation};
pub use apply::{Applied, ApplyOptions, apply_xfdf, apply_xfdf_described, apply_xfdf_with};
pub use create::{FIELD_FONT_SIZES, NewField, NewFieldKind, add_field};
pub use drawing::{Shape, TextAnchor, add_link, draw_shapes};
pub use edit::{
    remove_field_appearances, rename_button_state, set_field_font_size, set_field_label,
};
pub use fields::{Field, FieldChoice, FieldKind, FieldValue, field_values, fields, name_text};
pub use fill::{
    FillOptions, FillValue, Filled, Written, fill_fields, fill_fields_with, unfill_fields,
};
pub use flatten::Flattened;
pub use font::TextFonts;
pub use image::{MAX_PIXELS, PictureError};
pub use photos::{PhotoPages, add_photo_pages, insert_image, photos_document};
pub use redactions::{Redactions, apply_redactions};
pub use signatures::remove_signatures;
pub use stamp::{Stamp, stamp_images};
pub use template::{Cleared, TemplateContent, TemplateOptions, clear_template, template_content};
pub use widget::add_widget;

/// Everything that can go wrong. Messages never hold a value of the document or of the XFDF.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The XFDF is not what a signing page writes.
    #[error(transparent)]
    Xfdf(#[from] xfdf::Refused),
    /// An annotation or a picture cannot be placed (1-based position in the XFDF or the list).
    #[error("annotation {position} {reason}")]
    Placement { position: usize, reason: String },
    /// A picture cannot be read.
    #[error("picture {position} {source}")]
    Picture {
        position: usize,
        source: PictureError,
    },
    /// Reading or changing the document failed.
    #[error(transparent)]
    Pdf(#[from] sealwax_core::Error),
    /// A source of [`merge`] could not be flattened or appended (1-based position).
    #[error("source {position}: {error}")]
    Source { position: usize, error: Box<Error> },
}

/// Result type of this crate.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Merge documents into a new one, in the given order: each is flattened first, so that two
/// sources' fields of one name never meet and nothing stays editable, then its pages are
/// appended. The new document has their pages only: no outlines, form or catalog of theirs,
/// as a merge that inserts pages into a new document and then flattens them.
///
/// # Errors
///
/// [`Error::Source`] with the position of a source that cannot be flattened or appended.
pub fn merge(sources: Vec<Document>) -> Result<(Document, Vec<Flattened>)> {
    let mut merged = Document::empty()?;
    let mut reports = Vec::with_capacity(sources.len());
    for (index, mut source) in sources.into_iter().enumerate() {
        let failed = |error: Error| Error::Source {
            position: index + 1,
            error: Box::new(error),
        };
        source.check_time().map_err(|e| failed(e.into()))?;
        reports.push(flatten::flatten(&mut source).map_err(|e| failed(e.into()))?);
        merged.append_pages(&source).map_err(|e| failed(e.into()))?;
    }
    Ok((merged, reports))
}

/// Flatten every annotation of the document into its page, but links, and take its form out.
/// The form goes with the signature permissions and the validation data
/// ([`Document::remove_form`]): when that takes signature data out, an incremental save is
/// refused from then on.
///
/// # Errors
///
/// [`Error::Pdf`] when the document cannot be read.
pub fn flatten(doc: &mut Document) -> Result<Flattened> {
    Ok(flatten::flatten(doc)?)
}

/// Flatten the form fields only: each widget painted into its page with its current appearance
/// (drawn where it has none), the form taken out; every other annotation (comments, highlights,
/// links) stays as it is.
/// The form goes with the signature permissions and the validation data
/// ([`Document::remove_form`]): when that takes signature data out, an incremental save is
/// refused from then on.
///
/// # Errors
///
/// [`Error::Pdf`] when the document cannot be read.
pub fn flatten_fields(doc: &mut Document) -> Result<Flattened> {
    Ok(flatten::flatten_scope(doc, flatten::Scope::Fields)?)
}
