//! What applying an XFDF and stamping pictures share: what the pictures may spend, the page a
//! rectangle is on, and the matrices that place a mark in it.

use sealwax_core::{Document, ObjId, PageGeometry, Rect};

use crate::{Error, Result, image};

/// What the pictures of one XFDF or one list of stamps may spend, checked before any page
/// changes: as many marks as the document's limits allow annotations on a page
/// (`max_annotations`), each picture and all of them together within `max_image_pixels`, each
/// picture read whole once (and its pixels dropped) so that one that does not read refuses them
/// all.
pub(crate) struct Budget {
    pixels_left: u64,
}

impl Budget {
    pub(crate) fn new(doc: &Document, marks: usize) -> Result<Self> {
        let limits = doc.limits();
        if u64::try_from(marks).unwrap_or(u64::MAX) > limits.max_annotations {
            return Err(sealwax_core::Error::LimitExceeded {
                what: "max_annotations",
            }
            .into());
        }
        Ok(Self {
            pixels_left: limits.max_image_pixels,
        })
    }

    pub(crate) fn picture(&mut self, png: &[u8], position: usize) -> Result<()> {
        let pixels = image::pixels(png).map_err(|source| Error::Picture { position, source })?;
        self.pixels_left =
            self.pixels_left
                .checked_sub(pixels)
                .ok_or(sealwax_core::Error::LimitExceeded {
                    what: "max_image_pixels",
                })?;
        image::decode(png).map_err(|source| Error::Picture { position, source })?;
        Ok(())
    }
}

/// The page an annotation goes on, once its rectangle is known to be drawable there: not empty,
/// its centre on the page's crop box (at least half of it shows; a check box the signing page grows
/// a little over the edge is drawn, one off the page is not).
/// The page `page_number` of `pages` (the document's page objects, `geometry` their geometry), if
/// `rect` is on it.
pub(crate) fn checked_page(
    pages: &[Option<ObjId>],
    geometry: &[PageGeometry],
    page_number: usize,
    rect: Rect,
    position: usize,
) -> Result<ObjId> {
    let index = page_number.checked_sub(1).filter(|i| *i < pages.len());
    let (Some(Some(page)), Some(crop)) = (
        index.and_then(|i| pages.get(i)).copied(),
        index.and_then(|i| geometry.get(i)).map(|g| g.crop_box),
    ) else {
        return Err(Error::Placement {
            position,
            reason: format!("is on page {page_number}, the PDF has {}", pages.len()),
        });
    };
    if !(rect.x2 > rect.x1 && rect.y2 > rect.y1) {
        return Err(Error::Placement {
            position,
            reason: "has an empty rectangle".to_owned(),
        });
    }
    let (centre_x, centre_y) = ((rect.x1 + rect.x2) / 2.0, (rect.y1 + rect.y2) / 2.0);
    if !(crop.x1 <= centre_x && centre_x <= crop.x2 && crop.y1 <= centre_y && centre_y <= crop.y2) {
        return Err(Error::Placement {
            position,
            reason: "is outside its page".to_owned(),
        });
    }
    Ok(page)
}

/// The matrix that draws a `width` x `height` picture contained in `rect` and centred, never
/// stretched.
/// What draws a mark turned `rotation` degrees counterclockwise in `rect`: the matrix from the
/// mark's own space (origin at its bottom-left corner as shown) to user space, and the mark's
/// width and height as shown (`rect`'s sides swapped by a quarter turn).
pub(crate) fn turned(rect: Rect, rotation: u16) -> ([f64; 6], f64, f64) {
    let (width, height) = (rect.x2 - rect.x1, rect.y2 - rect.y1);
    match rotation {
        90 => ([0.0, 1.0, -1.0, 0.0, rect.x2, rect.y1], height, width),
        180 => ([-1.0, 0.0, 0.0, -1.0, rect.x2, rect.y2], width, height),
        270 => ([0.0, -1.0, 1.0, 0.0, rect.x1, rect.y2], height, width),
        _ => ([1.0, 0.0, 0.0, 1.0, rect.x1, rect.y1], width, height),
    }
}

/// `first` then `then`, as `cm` operators in that order compose.
pub(crate) fn multiply(first: [f64; 6], then: [f64; 6]) -> [f64; 6] {
    let [a, b, c, d, e, f] = first;
    let [a2, b2, c2, d2, e2, f2] = then;
    [
        a * a2 + b * c2,
        a * b2 + b * d2,
        c * a2 + d * c2,
        c * b2 + d * d2,
        e * a2 + f * c2 + e2,
        e * b2 + f * d2 + f2,
    ]
}

pub(crate) fn contained(rect: Rect, width: u32, height: u32) -> [f64; 6] {
    let (w, h) = (f64::from(width), f64::from(height));
    let scale = ((rect.x2 - rect.x1) / w).min((rect.y2 - rect.y1) / h);
    let (drawn_w, drawn_h) = (w * scale, h * scale);
    let left = rect.x1 + (rect.x2 - rect.x1 - drawn_w) / 2.0;
    let bottom = rect.y1 + (rect.y2 - rect.y1 - drawn_h) / 2.0;
    [drawn_w, 0.0, 0.0, drawn_h, left, bottom]
}
