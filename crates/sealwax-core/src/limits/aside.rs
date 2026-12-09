//! What hayro reads again each time something is drawn, past its content: the colour space of an
//! image, what says whether it shows, and the layers of the document where it starts anew.

use hayro_syntax::object::{Array, Dict, Object};
use hayro_syntax::page::Page;

use super::Walker;
use super::named::written;
use crate::error::Result;

impl<'a> Walker<'a> {
    /// Know what starting to interpret a pattern, a soft mask, a glyph or an annotation of the
    /// document of `page` costs: hayro reads its catalog, and the layers that are off, each time.
    pub(super) fn know_start(&mut self, page: &Page<'a>) -> Result<()> {
        if self.start.is_some() {
            return Ok(());
        }
        let xref = page.xref();
        let mut bytes = 0;
        if let Some(catalog) = xref.get::<Dict<'a>>(xref.root_id()) {
            bytes += catalog.data().len();
            if let Some(layers) = catalog.get::<Dict<'a>>(b"OCProperties") {
                bytes += layers.data().len() + array(&layers, b"OCGs");
                if let Some(shown) = layers.get::<Dict<'a>>(b"D") {
                    bytes += shown.data().len() + array(&shown, b"ON") + array(&shown, b"OFF");
                }
            }
        }
        self.start = Some(self.read(bytes)?);
        Ok(())
    }

    /// What starting to interpret costs, as [`Walker::know_start`] found.
    pub(super) fn start(&self) -> u64 {
        self.start.unwrap_or(0)
    }

    /// What reading the group of `dict`, a form or an image, and the layers it shows in costs.
    pub(super) fn shown_in(&mut self, dict: &Dict<'a>) -> Result<u64> {
        let group = dict.get::<Dict<'a>>(b"Group");
        let layer = dict.get::<Dict<'a>>(b"OC");
        let bytes = group.map_or(0, |group| group.data().len());
        Ok(self
            .read(bytes)?
            .saturating_add(self.layer(layer.as_ref())?))
    }

    /// What reading `layer`, or the layers it is made of, costs.
    pub(super) fn layer(&mut self, layer: Option<&Dict<'a>>) -> Result<u64> {
        self.read(layer.map_or(0, |layer| layer.data().len() + array(layer, b"OCGs")))
    }
}

/// The bytes of the array `key` of `dict`, when it is in another object.
fn array(dict: &Dict<'_>, key: &[u8]) -> usize {
    match (dict.get_ref(key), dict.get::<Array<'_>>(key)) {
        (Some(_), Some(array)) => written(&Object::Array(array)).map_or(0, <[u8]>::len),
        _ => 0,
    }
}
