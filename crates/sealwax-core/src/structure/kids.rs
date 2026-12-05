//! The kids of a node of the structure tree (its `/K`), some taken out: in place, in an array of
//! its own, and in the elements written in place among them.

use std::collections::HashSet;

use crate::document::Document;
use crate::error::{Error, Result};
use crate::object::{Dict, ObjId, Object};

/// How many kids one walk of a structure tree looks at.
const MAX_KIDS: usize = 1 << 22;

/// How deep elements written in place, and the arrays of their own they list their kids in, are
/// followed.
const MAX_DEPTH: usize = 32;

/// What picks the kids of a `/K` to take out: from the kid as written, and its dictionary.
pub(super) type Drop<'a> = dyn FnMut(&Document, &Object, Option<&Dict>) -> Result<bool> + 'a;

/// What one walk of a structure tree went through: how many kids, and the arrays of their own,
/// each filtered once wherever it is listed from.
#[derive(Default)]
pub(super) struct Walk {
    kids: usize,
    arrays: HashSet<ObjId>,
}

impl Walk {
    /// Count one more kid looked at, and check the deadline now and then.
    fn look(&mut self, doc: &Document) -> Result<()> {
        self.kids += 1;
        if self.kids > MAX_KIDS {
            return Err(Error::LimitExceeded {
                what: "structure_kids",
            });
        }
        if self.kids.is_multiple_of(1024) {
            doc.check_time()?;
        }
        Ok(())
    }
}

/// A `/K` with kids taken out.
pub(super) struct Kept {
    /// What is left: `None` when nothing is.
    pub(super) kids: Option<Object>,
    /// The elements of their own it lists, to walk.
    pub(super) elements: Vec<ObjId>,
    /// Whether a kid was taken out.
    pub(super) changed: bool,
}

impl Kept {
    fn unchanged(kids: Object) -> Self {
        Self {
            kids: Some(kids),
            elements: Vec::new(),
            changed: false,
        }
    }
}

impl Document {
    /// `kids` (a `/K`) without the kids `drop` picks, in the elements written in place among
    /// them too, and without the elements in place that leaves without kids. An array of its own
    /// is filtered once in `walk` and written over: what is left still refers to it.
    ///
    /// # Errors
    /// [`Error::LimitExceeded`] past [`MAX_KIDS`] kids in `walk`, or [`MAX_DEPTH`] levels;
    /// [`Error::Timeout`] past the document's deadline.
    pub(super) fn kept_kids(
        &mut self,
        kids: &Object,
        drop: &mut Drop<'_>,
        walk: &mut Walk,
    ) -> Result<Kept> {
        self.kept_kids_at(kids, drop, walk, 0)
    }

    fn kept_kids_at(
        &mut self,
        kids: &Object,
        drop: &mut Drop<'_>,
        walk: &mut Walk,
        depth: usize,
    ) -> Result<Kept> {
        if depth > MAX_DEPTH {
            return Err(Error::LimitExceeded {
                what: "structure_nesting",
            });
        }
        if let Object::Ref(id) = kids
            && let Some(Object::Array(items)) = self.object(*id)?
        {
            return self.kept_array(*id, items, drop, walk, depth);
        }
        let items = match kids {
            Object::Array(items) => items.clone(),
            other => vec![other.clone()],
        };
        let (left, mut kept) = self.kept_items(items, drop, walk, depth)?;
        if kept.changed {
            kept.kids = (!left.is_empty()).then_some(Object::Array(left));
        } else {
            kept.kids = Some(kids.clone());
        }
        Ok(kept)
    }

    /// The array of its own `id`, holding `items`: filtered, and written over, unless `walk`
    /// already did; as kids, `None` when nothing is left in it.
    fn kept_array(
        &mut self,
        id: ObjId,
        items: Vec<Object>,
        drop: &mut Drop<'_>,
        walk: &mut Walk,
        depth: usize,
    ) -> Result<Kept> {
        if !walk.arrays.insert(id) {
            return Ok(Kept::unchanged(Object::Ref(id)));
        }
        let (left, mut kept) = self.kept_items(items, drop, walk, depth)?;
        let emptied = kept.changed && left.is_empty();
        if kept.changed {
            self.set_object(id, Object::Array(left));
        }
        kept.kids = (!emptied).then_some(Object::Ref(id));
        Ok(kept)
    }

    /// `items`, the kids of a `/K`, without those `drop` picks, and without the elements in place
    /// that leaves without kids: what is left, and what was found (its kids not set).
    fn kept_items(
        &mut self,
        items: Vec<Object>,
        drop: &mut Drop<'_>,
        walk: &mut Walk,
        depth: usize,
    ) -> Result<(Vec<Object>, Kept)> {
        let mut kept = Kept {
            kids: None,
            elements: Vec::new(),
            changed: false,
        };
        let mut left = Vec::with_capacity(items.len());
        for item in items {
            walk.look(self)?;
            let dict = match &item {
                Object::Ref(id) => self
                    .object(*id)?
                    .and_then(|object| object.as_dict().cloned()),
                Object::Dict(dict) => Some(dict.clone()),
                _ => None,
            };
            if drop(self, &item, dict.as_ref())? {
                kept.changed = true;
                continue;
            }
            match (item, dict) {
                (Object::Ref(id), Some(dict)) if dict.contains_key(b"S") => {
                    kept.elements.push(id);
                    left.push(Object::Ref(id));
                }
                (Object::Dict(_), Some(dict)) if dict.contains_key(b"S") => {
                    if let Some(element) = self.kept_in_place(dict, drop, walk, depth, &mut kept)? {
                        left.push(Object::Dict(element));
                    }
                }
                (item, _) => left.push(item),
            }
        }
        Ok((left, kept))
    }

    /// The element written in place `element`, its kids taken out as `drop` picks (counted in
    /// `kept`): `None` when that leaves it without kids.
    fn kept_in_place(
        &mut self,
        mut element: Dict,
        drop: &mut Drop<'_>,
        walk: &mut Walk,
        depth: usize,
        kept: &mut Kept,
    ) -> Result<Option<Dict>> {
        let Some(inner) = element.get(b"K").cloned() else {
            return Ok(Some(element));
        };
        let nested = self.kept_kids_at(&inner, drop, walk, depth + 1)?;
        kept.elements.extend(nested.elements);
        if !nested.changed {
            return Ok(Some(element));
        }
        kept.changed = true;
        Ok(nested.kids.map(|kids| {
            element.insert("K", kids);
            element
        }))
    }
}

/// Set `/K` of `node` to `kids`, or take it out when nothing is left.
pub(super) fn set_kids(node: &mut Dict, kids: Option<Object>) {
    match kids {
        Some(kids) => {
            node.insert("K", kids);
        }
        None => {
            node.remove(b"K");
        }
    }
}
