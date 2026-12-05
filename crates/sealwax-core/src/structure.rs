//! The structure tree of a tagged document (ISO 32000-1, 14.7) once annotations are out of the
//! pages: what ties it to them goes too, so that a full save no longer writes them, nor what they
//! hold.

use std::collections::{HashMap, HashSet};

use crate::document::Document;
use crate::error::Result;
use crate::object::{Dict, ObjId, Object};

/// How many elements of a structure tree, and nodes of its parent tree, are walked.
const MAX_NODES: usize = 1 << 20;

/// How deep elements written in place in a `/K`, and the parent tree, are followed.
const MAX_DEPTH: usize = 32;

/// What the walk of the structure tree took out.
#[derive(Default)]
struct Untied {
    /// How many object references (`/OBJR`) went.
    references: usize,
    /// The elements of their own it left without kids.
    emptied: Vec<ObjId>,
    /// The parent of each element walked: an element, or the root (`None`).
    parents: HashMap<ObjId, Option<ObjId>>,
    /// The `/StructParent` keys of the annotations whose references went.
    keys: HashSet<i64>,
}

/// A `/K` with kids taken out.
struct Kept {
    /// What is left: `None` when nothing is.
    kids: Option<Object>,
    /// The elements of their own it holds, to walk.
    elements: Vec<ObjId>,
    /// Whether a kid was taken out.
    changed: bool,
}

impl Document {
    /// Take out of the structure tree what ties it to annotations no page lists any more, once
    /// they are out of the pages (taken out here, or by another engine): each object reference
    /// (`/OBJR`) to such an annotation, the elements that leaves without kids, up the tree but
    /// not its root, each written over with null, and the annotation's entry in the parent tree
    /// (`/ParentTree`). A full save then leaves the annotations out, and what they hold (a
    /// field's value, a comment's text and its author). The annotations the pages still list, and
    /// references to anything but an annotation (a form XObject), stay. A document without a
    /// structure tree, or with nothing to take out, is left as it is. Returns how many references
    /// were taken out.
    ///
    /// The operations of sealwax that take annotations out of pages (flattening, redaction,
    /// clearing a template, removing signatures, [`Document::clear_flattened_form`]) call it; a
    /// caller that takes annotations out by other means calls it before saving.
    ///
    /// # Errors
    /// [`crate::Error::LimitExceeded`] when an object nests deeper than sealwax accepts, or past
    /// the document's deadline.
    pub fn untie_removed_annotations(&mut self) -> Result<usize> {
        if self.node(None)?.is_none() {
            return Ok(0);
        }
        let listed = self.listed_annotations()?;
        let untied = self.untie_elements(&listed)?;
        if untied.references == 0 {
            return Ok(0);
        }
        self.remove_emptied(&untied)?;
        self.remove_parent_entries(&untied.keys)?;
        Ok(untied.references)
    }

    /// The annotations the pages list in their `/Annots`, as objects of their own.
    fn listed_annotations(&self) -> Result<HashSet<ObjId>> {
        let mut listed = HashSet::new();
        for id in self.page_ids().into_iter().flatten() {
            self.check_time()?;
            if let Some((annotations, _)) = self.page_annotations(id)? {
                listed.extend(annotations.iter().filter_map(Object::as_ref_id));
            }
        }
        Ok(listed)
    }

    /// Walk the structure tree, and take out of each `/K` the object references to an annotation
    /// `listed` does not hold.
    fn untie_elements(&mut self, listed: &HashSet<ObjId>) -> Result<Untied> {
        let mut untied = Untied::default();
        let roots = self.untie_kids(None, listed, &mut untied)?;
        let mut stack: Vec<(ObjId, Option<ObjId>)> =
            roots.into_iter().map(|element| (element, None)).collect();
        let mut walked = 0usize;
        while let Some((id, parent)) = stack.pop() {
            self.check_time()?;
            walked += 1;
            if walked > MAX_NODES {
                break;
            }
            if untied.parents.contains_key(&id) {
                continue;
            }
            untied.parents.insert(id, parent);
            let elements = self.untie_kids(Some(id), listed, &mut untied)?;
            stack.extend(elements.into_iter().map(|element| (element, Some(id))));
        }
        Ok(untied)
    }

    /// Take out of the `/K` of `node` (an element, or the root when `None`) the object references
    /// to an annotation `listed` does not hold: the elements it holds, to walk.
    fn untie_kids(
        &mut self,
        node: Option<ObjId>,
        listed: &HashSet<ObjId>,
        untied: &mut Untied,
    ) -> Result<Vec<ObjId>> {
        let Some(mut dict) = self.node(node)? else {
            return Ok(Vec::new());
        };
        let Some(kids) = dict.get(b"K").cloned() else {
            return Ok(Vec::new());
        };
        let kept = self.kept_kids(&kids, &mut |doc, _, kid| doc.untie(kid, listed, untied))?;
        if kept.changed {
            if kept.kids.is_none()
                && let Some(id) = node
            {
                untied.emptied.push(id);
            }
            set_kids(&mut dict, kept.kids);
            self.store_node(node, dict)?;
        }
        Ok(kept.elements)
    }

    /// Whether a kid, whose dictionary is `dict`, is an object reference to an annotation
    /// `listed` does not hold: counted in `untied`, with the annotation's `/StructParent` key.
    fn untie(
        &self,
        dict: Option<&Dict>,
        listed: &HashSet<ObjId>,
        untied: &mut Untied,
    ) -> Result<bool> {
        let Some(dict) = dict else {
            return Ok(false);
        };
        let Some(id) = dict.get(b"Obj").and_then(Object::as_ref_id) else {
            return Ok(false);
        };
        if dict.contains_key(b"S") || listed.contains(&id) {
            return Ok(false);
        }
        let Some(Object::Dict(annotation)) = self.object(id)? else {
            return Ok(false);
        };
        if !annotation.contains_key(b"Subtype") || !annotation.contains_key(b"Rect") {
            return Ok(false);
        }
        untied.references += 1;
        if let Some(key) = annotation.get(b"StructParent").and_then(Object::as_i64) {
            untied.keys.insert(key);
        }
        Ok(true)
    }

    /// `kids` (a `/K`, in place or referred to) without the kids `drop` picks, in the elements
    /// written in place in it too, and without the elements in place that leaves without kids.
    fn kept_kids(&self, kids: &Object, drop: &mut Drop<'_>) -> Result<Kept> {
        self.kept_kids_at(kids, drop, 0)
    }

    fn kept_kids_at(&self, kids: &Object, drop: &mut Drop<'_>, depth: usize) -> Result<Kept> {
        let mut kept = Kept {
            kids: None,
            elements: Vec::new(),
            changed: false,
        };
        let mut left = Vec::new();
        for item in self.kid_items(kids)? {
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
                (Object::Dict(_), Some(dict)) if depth < MAX_DEPTH && dict.contains_key(b"S") => {
                    if let Some(element) = self.kept_in_place(dict, drop, depth, &mut kept)? {
                        left.push(Object::Dict(element));
                    }
                }
                (item, _) => left.push(item),
            }
        }
        kept.kids = if !kept.changed {
            Some(kids.clone())
        } else if left.is_empty() {
            None
        } else {
            Some(Object::Array(left))
        };
        Ok(kept)
    }

    /// The kids a `/K` lists: its array, the array it refers to, or itself.
    fn kid_items(&self, kids: &Object) -> Result<Vec<Object>> {
        Ok(match kids {
            Object::Array(items) => items.clone(),
            Object::Ref(id) => match self.object(*id)? {
                Some(Object::Array(items)) => items,
                _ => vec![kids.clone()],
            },
            other => vec![other.clone()],
        })
    }

    /// The element written in place `element`, its kids taken out as `drop` picks (counted in
    /// `kept`): `None` when that leaves it without kids.
    fn kept_in_place(
        &self,
        mut element: Dict,
        drop: &mut Drop<'_>,
        depth: usize,
        kept: &mut Kept,
    ) -> Result<Option<Dict>> {
        let Some(inner) = element.get(b"K").cloned() else {
            return Ok(Some(element));
        };
        let nested = self.kept_kids_at(&inner, drop, depth + 1)?;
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

    /// Take the elements `untied` left without kids out of their parents' `/K`, and the parents
    /// that leaves without kids, up to the root, which stays; each written over with null.
    fn remove_emptied(&mut self, untied: &Untied) -> Result<()> {
        let mut gone = HashSet::new();
        let mut emptied = untied.emptied.clone();
        while let Some(id) = emptied.pop() {
            self.check_time()?;
            if !gone.insert(id) {
                continue;
            }
            self.set_object(id, Object::Null);
            let Some(&parent) = untied.parents.get(&id) else {
                continue;
            };
            if self.leave_parent(parent, id)?
                && let Some(parent) = parent
            {
                emptied.push(parent);
            }
        }
        Ok(())
    }

    /// Take the element `id` out of the `/K` of `parent` (the root when `None`): whether that
    /// leaves the parent without kids.
    fn leave_parent(&mut self, parent: Option<ObjId>, id: ObjId) -> Result<bool> {
        let Some(mut dict) = self.node(parent)? else {
            return Ok(false);
        };
        let Some(kids) = dict.get(b"K").cloned() else {
            return Ok(false);
        };
        let kept = self.kept_kids(&kids, &mut |_, kid, _| Ok(kid.as_ref_id() == Some(id)))?;
        if !kept.changed {
            return Ok(false);
        }
        let left = kept.kids.is_none();
        set_kids(&mut dict, kept.kids);
        self.store_node(parent, dict)?;
        Ok(left)
    }

    /// Take `keys` out of the structure tree's parent tree where their value is no array: an
    /// element, not the list of a page's content.
    fn remove_parent_entries(&mut self, keys: &HashSet<i64>) -> Result<()> {
        if keys.is_empty() {
            return Ok(());
        }
        let Some(mut root) = self.node(None)? else {
            return Ok(());
        };
        let Some(tree) = root.get(b"ParentTree").cloned() else {
            return Ok(());
        };
        let entry = |doc: &Document, key: i64, value: &Object| -> Result<bool> {
            Ok(keys.contains(&key) && doc.list_items(value)?.is_none())
        };
        if let Some(tree) = self.number_tree_without(&tree, &entry)? {
            root.insert("ParentTree", tree);
            self.store_node(None, root)?;
        }
        Ok(())
    }

    /// The dictionary of `node`: an element, or the structure tree's root (`/StructTreeRoot` of
    /// the catalog) when `None`.
    fn node(&self, node: Option<ObjId>) -> Result<Option<Dict>> {
        if let Some(id) = node {
            return Ok(self
                .object(id)?
                .and_then(|object| object.as_dict().cloned()));
        }
        let Some(Object::Dict(catalog)) = self.object(self.catalog_id())? else {
            return Ok(None);
        };
        Ok(match catalog.get(b"StructTreeRoot") {
            Some(Object::Ref(id)) => self.object(*id)?.and_then(|root| root.as_dict().cloned()),
            Some(Object::Dict(root)) => Some(root.clone()),
            _ => None,
        })
    }

    /// Write `dict` as `node`: over the element, or as the structure tree's root (over its object,
    /// or in the catalog) when `None`.
    fn store_node(&mut self, node: Option<ObjId>, dict: Dict) -> Result<()> {
        if let Some(id) = node {
            self.set_object(id, Object::Dict(dict));
            return Ok(());
        }
        let catalog_id = self.catalog_id();
        let Some(Object::Dict(mut catalog)) = self.object(catalog_id)? else {
            return Ok(());
        };
        match catalog.get(b"StructTreeRoot") {
            Some(Object::Ref(id)) => self.set_object(*id, Object::Dict(dict)),
            _ => {
                catalog.insert("StructTreeRoot", Object::Dict(dict));
                self.set_object(catalog_id, Object::Dict(catalog));
            }
        }
        Ok(())
    }
}

/// What picks the kids of a `/K` to take out: from the kid as written, and its dictionary.
type Drop<'a> = dyn FnMut(&Document, &Object, Option<&Dict>) -> Result<bool> + 'a;

/// Set `/K` of `node` to `kids`, or take it out when nothing is left.
fn set_kids(node: &mut Dict, kids: Option<Object>) {
    match kids {
        Some(kids) => {
            node.insert("K", kids);
        }
        None => {
            node.remove(b"K");
        }
    }
}
