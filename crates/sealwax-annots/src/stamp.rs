//! Pictures drawn at rectangles of the signing page's frame.

use std::collections::BTreeMap;
use std::fmt;

use sealwax_core::{Document, ObjId};

use crate::page::Placed;
use crate::place::{Budget, checked_page, contained};
use crate::{Error, Result, image, page, pdf, xfdf};

/// A signer's picture and where it goes, in the frame of `position_metadata` (see [`xfdf`]): the
/// page unrotated, origin at the top-left corner of its crop box, y downward, in points.
#[derive(Clone, PartialEq)]
pub struct Stamp {
    /// 1-based.
    pub page_number: usize,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub png: Vec<u8>,
    /// What the picture shows, said in words (`Signature of …`): its alternate description,
    /// which tagging (PDF/A level a) makes the alternate text of its figure.
    pub alt: Option<String>,
}

impl fmt::Debug for Stamp {
    // The picture is a signature: kept out of debug output and logs.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Stamp")
            .field("page_number", &self.page_number)
            .field("x", &self.x)
            .field("y", &self.y)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("png_bytes", &self.png.len())
            .field("alt", &self.alt.as_ref().map(|_| "…"))
            .finish()
    }
}

/// Draw each stamp's picture at its rectangle (see [`Stamp`]); returns the pictures drawn. Each
/// picture is contained in its rectangle and centred, never stretched, its transparency kept, and
/// drawn after the page's content, unrotated like its rectangle: the page's `/Rotate` turns it
/// with the page, as the signing page showed it.
///
/// # Errors
///
/// As [`apply_xfdf`] for a stamp it cannot place or a picture it cannot read; nothing is changed
/// then.
///
/// [`apply_xfdf`]: crate::apply_xfdf
pub fn stamp_images(doc: &mut Document, stamps: &[Stamp]) -> Result<usize> {
    let mut budget = Budget::new(doc, stamps.len())?;
    let pages = doc.page_ids();
    let geometry = doc.geometry();
    let mut prepared = Vec::with_capacity(stamps.len());
    for (index, stamp) in stamps.iter().enumerate() {
        let position = index + 1;
        let crop_box = stamp
            .page_number
            .checked_sub(1)
            .and_then(|i| geometry.get(i))
            .map(|page| page.crop_box)
            .ok_or_else(|| Error::Placement {
                position,
                reason: format!(
                    "is on page {}, the PDF has {}",
                    stamp.page_number,
                    geometry.len()
                ),
            })?;
        let values = [stamp.x, stamp.y, stamp.width, stamp.height];
        if !values.iter().all(|v| v.is_finite()) {
            return Err(Error::Placement {
                position,
                reason: "has a value that is not a number".to_owned(),
            });
        }
        let rect = xfdf::to_user_space(stamp.x, stamp.y, stamp.width, stamp.height, crop_box);
        let page = checked_page(&pages, &geometry, stamp.page_number, rect, position)?;
        doc.check_time()?;
        budget.picture(&stamp.png, position)?;
        prepared.push((page, &stamp.png, rect, stamp.alt.clone()));
    }
    let mut by_page: BTreeMap<ObjId, Vec<Placed>> = BTreeMap::new();
    for (index, (page, png, rect, alt)) in prepared.iter().enumerate() {
        doc.check_time()?;
        let decoded = image::decode(png).map_err(|source| Error::Picture {
            position: index + 1,
            source,
        })?;
        let image = image::add(doc, &decoded)?;
        by_page.entry(*page).or_default().push(Placed {
            xobject: image.id,
            matrix: contained(*rect, image.width, image.height),
            alt: alt.clone(),
        });
    }
    let mut handed_down = pdf::HandedDown::default();
    for (page, placed) in &by_page {
        page::draw(doc, *page, placed, &mut handed_down)?;
    }
    Ok(prepared.len())
}
