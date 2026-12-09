//! The resources several pages inherit, when they are written in a node of the page tree: each page
//! written with its own copy would make a small file a huge one.

use std::collections::HashMap;
use std::rc::Rc;

use crate::error::Result;
use crate::object::{ObjId, Object};

/// The objects that hold resources inherited by several pages.
#[derive(Debug, Default)]
pub(crate) struct SharedResources {
    /// How many pages inherit each.
    pages: HashMap<*const Object, usize>,
    objects: HashMap<*const Object, ObjId>,
}

impl SharedResources {
    /// For pages that inherit `inherited`.
    pub(crate) fn new<'o>(inherited: impl IntoIterator<Item = &'o Rc<Object>>) -> Self {
        let mut shared = Self::default();
        for resources in inherited {
            *shared.pages.entry(Rc::as_ptr(resources)).or_default() += 1;
        }
        shared
    }

    /// The object that holds `resources`, which `add` makes the first time. None for those of one
    /// page, or already an object of their own.
    pub(crate) fn object(
        &mut self,
        resources: &Rc<Object>,
        add: impl FnOnce(&Object) -> Result<ObjId>,
    ) -> Result<Option<ObjId>> {
        let place = Rc::as_ptr(resources);
        let is_shared = self.pages.get(&place).is_some_and(|pages| *pages > 1);
        if !is_shared || !matches!(**resources, Object::Dict(_)) {
            return Ok(None);
        }
        if let Some(id) = self.objects.get(&place) {
            return Ok(Some(*id));
        }
        let id = add(resources)?;
        self.objects.insert(place, id);
        Ok(Some(id))
    }
}
