//! Pages written in the page tree itself, and not as objects of their own as they should be
//! (ISO 32000-1, 7.7.3.2): each is given a number, under which it is read, changed and saved.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use hayro_syntax::Pdf;
use hayro_syntax::object::{Object as HayroObject, ObjectIdentifier};

use super::Document;
use crate::error::Result;
use crate::object::ObjId;

/// The pages written in the page tree, by index: the identifier each was given, and that of the
/// object it is written in.
pub(super) type Direct = HashMap<usize, (ObjId, ObjId)>;

impl Document {
    /// Give a number to each page that has none of its own.
    pub(super) fn number_direct_pages(&mut self) -> Result<()> {
        for (index, holder) in direct_pages(&self.pdf) {
            let id = ObjId::new(self.next_free_number()?);
            self.next_number = id.number.saturating_add(1);
            self.direct.insert(index, (id, holder));
        }
        Ok(())
    }

    /// The object page `id` is written in, when it is in the page tree.
    pub(crate) fn holder_of_page(&self, id: ObjId) -> Option<ObjId> {
        let (_, holder) = self.direct.get(self.page_index.get(&id)?)?;
        Some(*holder)
    }

    /// Whether a page is written in the page tree.
    pub(crate) fn has_direct_pages(&self) -> bool {
        !self.direct.is_empty()
    }
}

/// The pages of `pdf` that are not the object they are said to be, or not the first, with that
/// object.
fn direct_pages(pdf: &Pdf) -> Vec<(usize, ObjId)> {
    let mut places: HashMap<ObjectIdentifier, Range<usize>> = HashMap::new();
    let mut taken = HashSet::new();
    let mut found = Vec::new();
    for (index, page) in pdf.pages().iter().enumerate() {
        let Some(id) = page.raw().obj_id() else {
            continue;
        };
        let around = places.entry(id).or_insert_with(|| {
            let object = pdf.xref().get::<HayroObject<'_>>(id);
            object.map_or(0..0, |object| match &object {
                // Without its bracket, it may start where its first item does.
                HayroObject::Array(array) => {
                    let within = place(array.data());
                    within.start.saturating_sub(1)..within.end
                }
                HayroObject::Dict(dict) => place(dict.data()),
                _ => 0..0,
            })
        });
        let own = place(page.raw().data());
        let is_within = around.start < own.start && own.end <= around.end;
        if (is_within || !taken.insert(id))
            && let Some(holder) = ObjId::from_hayro(id.into())
        {
            found.push((index, holder));
        }
    }
    found
}

/// Where `data` are in memory: those of an object are in those of the one it is written in.
fn place(data: &[u8]) -> Range<usize> {
    let start = data.as_ptr().addr();
    start..start.saturating_add(data.len())
}
