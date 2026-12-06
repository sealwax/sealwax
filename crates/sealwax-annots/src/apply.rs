//! An XFDF applied to a document: its marks checked and prepared before any page changes, then
//! drawn into the pages, after what the document's own annotations become.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use sealwax_core::{Dict, Document, ObjId, Object, Rect};

use crate::flatten::Flattened;
use crate::font::TextFonts;
use crate::page::Placed;
use crate::place::{Budget, checked_page, contained, multiply, turned};
use crate::{Error, Result, draw, flatten, font, image, page, pdf, xfdf};

/// What [`apply_xfdf`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[non_exhaustive]
pub struct Applied {
    /// Pictures drawn.
    pub pictures: usize,
    /// Free texts drawn.
    pub texts: usize,
    /// Drawings (`<ink>`: signatures drawn by hand) drawn.
    pub inks: usize,
    /// Characters of the texts WinAnsiEncoding does not have, drawn as `?`.
    pub characters_replaced: usize,
    /// Deletions read and, by design, not applied.
    pub deletions_ignored: usize,
    /// What flattening did, when asked.
    pub flattened: Option<Flattened>,
    /// The document's own annotations taken out, when [`ApplyOptions::remove_annotations`] asked
    /// it (links stay; popups are not counted).
    pub annotations_removed: usize,
    /// The pages that changed (from 0, in order): those the XFDF draws on, and those whose
    /// annotations were flattened or taken out. A viewer renders these again, and only these.
    pub pages: Vec<usize>,
}

/// How [`apply_xfdf_with`] treats what the document already has, and the fonts it draws texts
/// with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ApplyOptions {
    /// Flatten the document's annotations (links but) and its form into the pages first: the
    /// XFDF draws over what the signer saw. Off, they stay annotations. The form goes with its
    /// signature permissions and validation data ([`sealwax_core::Document::remove_form`]):
    /// when that takes signature data out of a signed document, an incremental save is refused from then on.
    pub flatten: bool,
    /// Take the document's annotations (links but) and its form out first, nothing of them
    /// painted: the pages show their content and the XFDF alone. Flattening then has nothing
    /// left to do. The form goes as when flattening, signature data included.
    pub remove_annotations: bool,
    /// TrueType or OpenType programs for the free texts, by the font the XFDF names, and for
    /// every other:
    /// embedded (the glyphs used), each character the font has drawn as it is. Without them,
    /// Helvetica, the characters WinAnsiEncoding lacks drawn as `?`.
    pub fonts: TextFonts,
}

impl ApplyOptions {
    /// Nothing flattened, nothing taken out.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// See [`ApplyOptions::flatten`].
    #[must_use]
    pub fn flatten(mut self, flatten: bool) -> Self {
        self.flatten = flatten;
        self
    }

    /// See [`ApplyOptions::remove_annotations`].
    #[must_use]
    pub fn remove_annotations(mut self, remove: bool) -> Self {
        self.remove_annotations = remove;
        self
    }

    /// See [`ApplyOptions::fonts`].
    #[must_use]
    pub fn fonts(mut self, fonts: TextFonts) -> Self {
        self.fonts = fonts;
        self
    }
}

/// What is drawn where, checked before any page changes.
enum Prepared {
    /// A PNG checked whole, decoded again when drawn: one picture's pixels at a time.
    Picture {
        png: Vec<u8>,
        rect: Rect,
        rotation: u16,
        alt: Option<String>,
    },
    Text {
        text: xfdf::Text,
    },
    Ink {
        ink: xfdf::Ink,
    },
}

/// Apply the XFDF a signing page exported: flatten what the document has when `flatten` is
/// set, then draw the XFDF's pictures, texts and drawings on top, in its order. Flattening takes
/// the form out with its signature permissions and validation data: when that takes signature data out of a signed document, an incremental save is refused from then on.
///
/// # Errors
///
/// [`Error::Xfdf`] for an XFDF outside the signing page's subset; [`Error::Placement`] or
/// [`Error::Picture`] for an annotation on a page the document does not have, with an empty
/// rectangle or one whose centre is off the page's crop box, or a picture that is not a readable
/// PNG of at most [`MAX_PIXELS`]. Nothing is changed then.
///
/// [`MAX_PIXELS`]: crate::MAX_PIXELS
pub fn apply_xfdf(doc: &mut Document, xfdf_text: &str, flatten: bool) -> Result<Applied> {
    apply_xfdf_with(
        doc,
        xfdf_text,
        &ApplyOptions::new().flatten(flatten),
        |_| None,
    )
}

/// [`apply_xfdf`], each picture given the alternate description `describe` says for it (from
/// its field, [`xfdf::Picture::field_id`], the caller knows whose signature it is): PDF/A level
/// a makes it the alternate text of the picture's figure. The XFDF names no one.
///
/// # Errors
///
/// As [`apply_xfdf`].
pub fn apply_xfdf_described(
    doc: &mut Document,
    xfdf_text: &str,
    flatten: bool,
    describe: impl Fn(&xfdf::Picture) -> Option<String>,
) -> Result<Applied> {
    apply_xfdf_with(
        doc,
        xfdf_text,
        &ApplyOptions::new().flatten(flatten),
        describe,
    )
}

/// [`apply_xfdf_described`], what the document already has treated as `options` says: its
/// annotations flattened, kept, or taken out. Several XFDF can be applied one after the other
/// (one per signed field), each drawn over the ones before.
///
/// # Errors
///
/// As [`apply_xfdf`]; nothing is changed then.
pub fn apply_xfdf_with(
    doc: &mut Document,
    xfdf_text: &str,
    options: &ApplyOptions,
    describe: impl Fn(&xfdf::Picture) -> Option<String>,
) -> Result<Applied> {
    let command = xfdf::read_command(xfdf_text)?;
    let programs = options.fonts.read()?;
    let mut budget = Budget::new(doc, command.marks.len())?;
    let pages = doc.page_ids();
    let geometry = doc.geometry();
    let mut prepared = Vec::with_capacity(command.marks.len());
    let mut changed = BTreeSet::new();
    for (index, mark) in command.marks.into_iter().enumerate() {
        doc.check_time()?;
        let position = index + 1;
        let (page_number, rect) = match &mark {
            xfdf::Mark::Picture(picture) => (picture.page_number, picture.rect),
            xfdf::Mark::Text(text) => (text.page_number, text.rect),
            xfdf::Mark::Ink(ink) => (ink.page_number, ink.rect),
        };
        let page = checked_page(&pages, &geometry, page_number, rect, position)?;
        changed.insert(page_number - 1);
        let item = match mark {
            xfdf::Mark::Picture(picture) => {
                budget.picture(&picture.png, position)?;
                let alt = describe(&picture);
                Prepared::Picture {
                    png: picture.png,
                    rect,
                    rotation: picture.rotation,
                    alt,
                }
            }
            xfdf::Mark::Text(text) => Prepared::Text { text },
            xfdf::Mark::Ink(ink) => Prepared::Ink { ink },
        };
        prepared.push((page, item));
    }
    doc.try_edit(|doc| {
        apply_prepared(
            doc,
            prepared,
            changed,
            &programs,
            options,
            command.deleted.len(),
        )
    })
}

#[expect(clippy::too_many_lines)]
fn apply_prepared(
    doc: &mut Document,
    prepared: Vec<(ObjId, Prepared)>,
    mut changed: BTreeSet<usize>,
    programs: &font::ReadFonts,
    options: &ApplyOptions,
    deletions_ignored: usize,
) -> Result<Applied> {
    let mut applied = Applied {
        deletions_ignored,
        ..Applied::default()
    };
    if options.flatten || options.remove_annotations {
        changed.extend(flatten::annotated_pages(doc)?);
    }
    if options.remove_annotations {
        applied.annotations_removed = flatten::remove_annotations(doc)?;
    }
    if options.flatten {
        applied.flattened = Some(flatten::flatten(doc)?);
    }
    applied.pages = changed.into_iter().collect();
    let mut by_page: BTreeMap<ObjId, Vec<Placed>> = BTreeMap::new();
    let mut helvetica: Option<ObjId> = None;
    let mut helvetica_bold: Option<ObjId> = None;
    // The programs embedded, by the program: one font per program for this XFDF's texts.
    let mut embedded: Vec<(Arc<sealwax_compose::font::FontProgram>, font::Embedded)> = Vec::new();
    for (page, item) in prepared {
        let placed = match item {
            Prepared::Picture {
                png,
                rect,
                rotation,
                alt,
            } => {
                doc.check_time()?;
                applied.pictures += 1;
                let decoded = image::decode(&png).map_err(|source| Error::Picture {
                    position: applied.pictures,
                    source,
                })?;
                let image = image::add(doc, &decoded)?;
                let (turn, width, height) = turned(rect, rotation);
                let shown = Rect::from_corners(0.0, 0.0, width, height);
                Placed {
                    xobject: image.id,
                    matrix: multiply(contained(shown, image.width, image.height), turn),
                    alt,
                }
            }
            Prepared::Ink { ink } => {
                applied.inks += 1;
                // The strokes in a form of their extent, their width around them.
                let points = || ink.strokes.iter().flatten();
                let half = ink.width / 2.0 + 1.0;
                let left = points().map(|p| p[0]).fold(f64::MAX, f64::min) - half;
                let bottom = points().map(|p| p[1]).fold(f64::MAX, f64::min) - half;
                let width = points().map(|p| p[0]).fold(f64::MIN, f64::max) + half - left;
                let height = points().map(|p| p[1]).fold(f64::MIN, f64::max) + half - bottom;
                let drawing = draw::ink(&ink.strokes, &ink.color, ink.width, [left, bottom]);
                let form =
                    doc.add_object(flatten::form_stream(&drawing, width, height, Dict::new()))?;
                Placed {
                    xobject: form,
                    matrix: [1.0, 0.0, 0.0, 1.0, left, bottom],
                    alt: None,
                }
            }
            Prepared::Text { text } => {
                applied.texts += 1;
                let (turn, width, height) = turned(text.rect, text.rotation);
                let mut fonts = Dict::new();
                let drawing = match programs.for_name(text.font.as_deref()) {
                    Some(program) => {
                        let at = match embedded.iter().position(|(p, _)| Arc::ptr_eq(p, program)) {
                            Some(at) => at,
                            None => {
                                let id = doc.add_object(Object::Null)?;
                                let resource = format!("SwF{}", embedded.len() + 1);
                                embedded.push((
                                    Arc::clone(program),
                                    font::Embedded::new(Arc::clone(program), id, resource),
                                ));
                                embedded.len() - 1
                            }
                        };
                        let font = &embedded[at].1;
                        let (drawing, replaced) = draw::free_text_with(&text, width, height, font);
                        applied.characters_replaced += replaced;
                        fonts.insert(font::TextFont::resource(font), Object::Ref(font.id()));
                        drawing
                    }
                    None if font::HelveticaBold::named(text.font.as_deref()) => {
                        let (drawing, replaced) =
                            draw::free_text_with(&text, width, height, &font::HelveticaBold);
                        applied.characters_replaced += replaced;
                        let font = match helvetica_bold {
                            Some(font) => font,
                            None => *helvetica_bold.insert(
                                doc.add_object(flatten::font_dict(flatten::Font::HelveticaBold))?,
                            ),
                        };
                        fonts.insert("HeBo", Object::Ref(font));
                        drawing
                    }
                    None => {
                        let (drawing, replaced) = draw::free_text(&text, width, height);
                        applied.characters_replaced += replaced;
                        let font = match helvetica {
                            Some(font) => font,
                            None => *helvetica.insert(doc.add_object(flatten::helvetica())?),
                        };
                        fonts.insert("Helv", Object::Ref(font));
                        drawing
                    }
                };
                let mut resources = Dict::new();
                resources.insert("Font", fonts);
                let form =
                    doc.add_object(flatten::form_stream(&drawing, width, height, resources))?;
                Placed {
                    xobject: form,
                    matrix: turn,
                    alt: None,
                }
            }
        };
        by_page.entry(page).or_default().push(placed);
    }
    for (_, font) in &embedded {
        font.write(doc)?;
    }
    let mut handed_down = pdf::HandedDown::default();
    for (page, placed) in &by_page {
        page::draw(doc, *page, placed, &mut handed_down)?;
    }
    Ok(applied)
}
