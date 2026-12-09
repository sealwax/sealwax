//! The geometry of pages: read from a page and what it inherits, and changed (a page turned, its
//! crop box, its user unit).

use std::collections::HashMap;
use std::rc::Rc;

use hayro_syntax::object::{
    Dict, MaybeRef, Object as HayroObject, ObjectIdentifier, Rect as HayroRect,
};
use hayro_syntax::page::{Page, Rotation as HayroRotation};
use hayro_syntax::xref::XRef;

use crate::document::{Document, Strays};
use crate::error::{Error, Result};
use crate::geometry::{PageGeometry, Rect, Rotation};
use crate::object::{Converter, ObjId, Object, StreamData};

/// The media box of a page that declares none, its own or inherited: US Letter, as PDFium and
/// other readers assume, where hayro would assume A4.
const LETTER: Rect = Rect {
    x1: 0.0,
    y1: 0.0,
    x2: 612.0,
    y2: 792.0,
};

/// How far up the page tree an inherited entry is looked for.
const MAX_TREE_DEPTH: usize = 32;

/// The media and crop boxes a node of the page tree hands down: its own, else its parent's.
pub(crate) type Boxes = (Option<HayroRect>, Option<HayroRect>);

/// `page_number`'s geometry. `inherited` holds what each node of the page tree hands down,
/// resolved once: a node with many kids is a large dictionary, read again for each kid
/// otherwise.
pub(crate) fn page_geometry(
    page_number: usize,
    page: &Page<'_>,
    xref: &XRef,
    strays: &Strays,
    inherited: &mut HashMap<ObjectIdentifier, Boxes>,
) -> PageGeometry {
    let raw = page.raw();
    // Both boxes from the same walk up the page tree, never mixed with hayro's own page boxes:
    // in a damaged file the two can resolve the parent differently, and hayro then falls back
    // on A4 where the walk found a box.
    let (media_box, crop_box) = page_boxes(raw, xref, strays, inherited);
    let media_box = media_box.map_or(LETTER, rect);
    let crop_box = crop_box.map_or(media_box, rect);
    let mut crop_box = crop_box.intersect(&media_box);
    // A crop box that leaves nothing visible (zero area, or outside the media box) is ignored, as
    // pdf.js does: the page shows its whole media box.
    if crop_box.width() <= 0.0 || crop_box.height() <= 0.0 {
        crop_box = media_box;
    }
    PageGeometry {
        page_number,
        media_box,
        crop_box,
        rotation: match page.rotation() {
            HayroRotation::None => Rotation::None,
            HayroRotation::Horizontal => Rotation::Quarter,
            HayroRotation::Flipped => Rotation::Half,
            HayroRotation::FlippedHorizontal => Rotation::ThreeQuarters,
        },
        // UserUnit is not inheritable (ISO 32000-1, table 30).
        user_unit: page
            .raw()
            .get::<f64>(b"UserUnit")
            .filter(|unit| unit.is_finite() && *unit > 0.0)
            .unwrap_or(1.0),
    }
}

/// The media and crop boxes of the page or, for each it lacks, of its nearest ancestor that has
/// one, at most [`MAX_TREE_DEPTH`] levels up.
pub(crate) fn page_boxes(
    page: &Dict<'_>,
    xref: &XRef,
    strays: &Strays,
    inherited: &mut HashMap<ObjectIdentifier, Boxes>,
) -> Boxes {
    // The ancestors whose boxes are not known yet, nearest first, and what the first known one
    // hands down.
    let mut unknown = Vec::new();
    let mut handed: Boxes = (None, None);
    let mut parent = strays.parent_of(page, xref);
    for _ in 1..MAX_TREE_DEPTH {
        let Some(node) = parent_node(parent, xref, |id| inherited.get(&id).copied(), &mut handed)
        else {
            break;
        };
        parent = strays.parent_of(&node, xref);
        unknown.push(node);
    }
    for node in unknown.iter().rev() {
        handed = (
            node.get::<HayroRect>(b"MediaBox").or(handed.0),
            node.get::<HayroRect>(b"CropBox").or(handed.1),
        );
        if let Some(id) = node.obj_id() {
            inherited.insert(id, handed);
        }
    }
    (
        page.get::<HayroRect>(b"MediaBox").or(handed.0),
        page.get::<HayroRect>(b"CropBox").or(handed.1),
    )
}

/// The node `parent` names, read, unless what it hands down is already `known`: then that goes
/// into `handed` and there is no node to read. Only an unknown node is read: a node with many
/// kids is a large dictionary.
pub(crate) fn parent_node<'a, T>(
    parent: Option<MaybeRef<Dict<'a>>>,
    xref: &'a XRef,
    known: impl FnOnce(ObjectIdentifier) -> Option<T>,
    handed: &mut T,
) -> Option<Dict<'a>> {
    match parent? {
        MaybeRef::Ref(reference) => {
            let id = ObjectIdentifier::from(reference);
            if let Some(found) = known(id) {
                *handed = found;
                return None;
            }
            xref.get::<Dict<'a>>(id)
        }
        MaybeRef::NotRef(node) => Some(node),
    }
}

fn rect(r: HayroRect) -> Rect {
    Rect::from_corners(r.x0, r.y0, r.x1, r.y1)
}

impl Document {
    /// For each page without its own `/Resources`, those of its nearest ancestor that has some:
    /// the same ones for all the pages that inherit them from it.
    pub(crate) fn inherited_resources(&self) -> Result<Vec<Option<Rc<Object>>>> {
        let converter = Converter {
            decrypted: self.trailer.encrypted(),
            stream_data: StreamData::Skip,
        };
        // What each node of the page tree hands down, resolved once: a node with many kids is a
        // large dictionary, read again for each kid otherwise.
        let mut handed_down: HashMap<ObjectIdentifier, Option<Rc<Object>>> = HashMap::new();
        self.pdf
            .pages()
            .iter()
            .map(|page| {
                let raw = page.raw();
                if raw.contains_key(b"Resources") {
                    return Ok(None);
                }
                let mut unknown = Vec::new();
                let mut handed = None;
                let mut parent = self.strays.parent_of(raw, self.pdf.xref());
                for _ in 0..MAX_TREE_DEPTH {
                    let Some(node) = parent_node(
                        parent,
                        self.pdf.xref(),
                        |id| handed_down.get(&id).cloned(),
                        &mut handed,
                    ) else {
                        break;
                    };
                    if let Some(value) = node.get_raw::<HayroObject<'_>>(b"Resources") {
                        handed = Some(Rc::new(converter.value(value)?));
                        unknown.push(node);
                        break;
                    }
                    parent = self.strays.parent_of(&node, self.pdf.xref());
                    unknown.push(node);
                }
                for node in unknown {
                    if let Some(id) = node.obj_id() {
                        handed_down.insert(id, handed.clone());
                    }
                }
                Ok(handed)
            })
            // Appended pages carry what they inherited.
            .chain(self.appended.iter().map(|_| Ok(None)))
            .collect()
    }

    /// The geometry of every page, in page order.
    ///
    /// Computed once: reading a damaged file can resolve the same object differently once hayro
    /// has repaired its cross-reference (hayro issue #1746), and a document must not change its
    /// geometry from one call to the next, nor between what it reports and what it saves.
    pub fn geometry(&self) -> Vec<PageGeometry> {
        let mut geometry = self.input_geometry().clone();
        for (index, rotation) in &self.rotations {
            if let Some(page) = geometry.get_mut(*index) {
                page.rotation = *rotation;
            }
        }
        for (index, crop_box) in &self.crop_boxes {
            if let Some(page) = geometry.get_mut(*index) {
                page.crop_box = *crop_box;
            }
        }
        for (index, unit) in &self.user_units {
            if let Some(page) = geometry.get_mut(*index) {
                page.user_unit = *unit;
            }
        }
        let first = geometry.len();
        geometry.extend(
            self.appended
                .iter()
                .enumerate()
                .map(|(index, (_, page))| PageGeometry {
                    page_number: first + index + 1,
                    ..*page
                }),
        );
        geometry
    }

    /// Turn pages where they are, by quarter turns clockwise added to their rotation
    /// (`/Rotate`, written on the page itself when it inherits it): the document keeps all it
    /// has (outline, structure, information, metadata), unlike [`Document::arrange`], which makes
    /// a new one. A page named twice turns twice.
    ///
    /// # Errors
    /// [`Error::InvalidArgument`] for a page the document does not have, nothing turned then.
    pub fn rotate_pages(&mut self, turns: &[(usize, i32)]) -> Result<()> {
        let ids = self.page_ids();
        if turns
            .iter()
            .any(|(index, _)| !matches!(ids.get(*index), Some(Some(_))))
        {
            return Err(Error::InvalidArgument { what: "page index" });
        }
        let mut geometry = self.geometry();
        for (index, quarter_turns) in turns {
            let Some(Some(id)) = ids.get(*index).copied() else {
                continue;
            };
            let rotation = geometry[*index].rotation.turned(*quarter_turns);
            geometry[*index].rotation = rotation;
            let Some(Object::Dict(mut page)) = self.object(id)? else {
                continue;
            };
            page.insert("Rotate", i64::from(rotation.degrees()));
            self.set_object(id, Object::Dict(page));
            match self.page_index.get(&id) {
                Some(input) => {
                    self.rotations.insert(*input, rotation);
                }
                None => {
                    if let Some((_, appended)) = self.appended.iter_mut().find(|(p, _)| *p == id) {
                        appended.rotation = rotation;
                    }
                }
            }
        }
        Ok(())
    }

    /// Give page `page_index` (from 0) the crop box `crop_box`, in its default user space: what
    /// a reader shows of it, the media box's part it covers (a reader clips it so).
    ///
    /// # Errors
    /// [`Error::InvalidArgument`] for a page the document does not have, or a crop box that
    /// leaves nothing of the media box.
    pub fn set_crop_box(&mut self, page_index: usize, crop_box: Rect) -> Result<()> {
        let geometry = self.geometry();
        let (Some(Some(id)), Some(page)) = (
            self.page_ids().get(page_index).copied(),
            geometry.get(page_index),
        ) else {
            return Err(Error::InvalidArgument { what: "page index" });
        };
        let clipped = crop_box.intersect(&page.media_box);
        let values = [crop_box.x1, crop_box.y1, crop_box.x2, crop_box.y2];
        if !values.iter().all(|v| v.is_finite())
            || clipped.width() <= 0.0
            || clipped.height() <= 0.0
        {
            return Err(Error::InvalidArgument { what: "crop box" });
        }
        let Some(Object::Dict(mut dict)) = self.object(id)? else {
            return Err(Error::InvalidArgument { what: "page index" });
        };
        dict.insert(
            "CropBox",
            vec![
                clipped.x1.into(),
                clipped.y1.into(),
                clipped.x2.into(),
                clipped.y2.into(),
            ],
        );
        self.set_object(id, Object::Dict(dict));
        match self.page_index.get(&id) {
            Some(input) => {
                self.crop_boxes.insert(*input, clipped);
            }
            None => {
                if let Some((_, appended)) = self.appended.iter_mut().find(|(p, _)| *p == id) {
                    appended.crop_box = clipped;
                }
            }
        }
        Ok(())
    }

    /// Give page `page_index` (from 0) the user unit `unit` (`/UserUnit`, PDF 1.6): the size of
    /// a unit of its space, in multiples of 1/72 inch. Its boxes, and the positions given to draw
    /// on it, stay in units of its space: a reader shows it `unit` times as large. A unit of 1,
    /// the default, takes the entry away.
    ///
    /// # Errors
    /// [`Error::InvalidArgument`] for a page the document does not have, or a unit that is not
    /// a finite number above 0.
    pub fn set_user_unit(&mut self, page_index: usize, unit: f64) -> Result<()> {
        let Some(Some(id)) = self.page_ids().get(page_index).copied() else {
            return Err(Error::InvalidArgument { what: "page index" });
        };
        if !(unit.is_finite() && unit > 0.0) {
            return Err(Error::InvalidArgument { what: "user unit" });
        }
        let Some(Object::Dict(mut dict)) = self.object(id)? else {
            return Err(Error::InvalidArgument { what: "page index" });
        };
        if (unit - 1.0).abs() < f64::EPSILON {
            dict.remove(b"UserUnit");
        } else {
            dict.insert("UserUnit", unit);
        }
        self.set_object(id, Object::Dict(dict));
        match self.page_index.get(&id) {
            Some(input) => {
                self.user_units.insert(*input, unit);
            }
            None => {
                if let Some((_, appended)) = self.appended.iter_mut().find(|(p, _)| *p == id) {
                    appended.user_unit = unit;
                }
            }
        }
        Ok(())
    }

    /// The geometry of the page whose object is `id`, as [`Document::geometry`] reports it,
    /// without measuring every page: `None` when `id` is no page of the document.
    pub fn page_geometry(&self, id: ObjId) -> Option<PageGeometry> {
        let input = self.input_geometry();
        if let Some(index) = self.page_index.get(&id) {
            return input.get(*index).map(|page| PageGeometry {
                rotation: self.rotations.get(index).copied().unwrap_or(page.rotation),
                crop_box: self.crop_boxes.get(index).copied().unwrap_or(page.crop_box),
                user_unit: self
                    .user_units
                    .get(index)
                    .copied()
                    .unwrap_or(page.user_unit),
                ..*page
            });
        }
        let (index, (_, page)) = self
            .appended
            .iter()
            .enumerate()
            .find(|(_, (page, _))| *page == id)?;
        Some(PageGeometry {
            page_number: input.len() + index + 1,
            ..*page
        })
    }

    /// The geometry of the pages of the input, measured once.
    fn input_geometry(&self) -> &Vec<PageGeometry> {
        self.geometry.get_or_init(|| {
            let mut inherited = HashMap::new();
            self.pdf
                .pages()
                .iter()
                .enumerate()
                .map(|(index, page)| {
                    page_geometry(
                        index + 1,
                        page,
                        self.pdf.xref(),
                        &self.strays,
                        &mut inherited,
                    )
                })
                .collect()
        })
    }
}
