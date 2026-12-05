//! The structure tree of a tagged document (ISO 32000-1, 14.7) once annotations are out of the
//! pages: what ties it to them goes too, so that a full save no longer writes them, nor what they
//! hold.

mod kids;

use std::collections::{HashMap, HashSet};

use crate::document::Document;
use crate::error::Result;
use crate::object::{Dict, ObjId, Object};
use kids::{Walk, set_kids};

/// A node of the structure tree: its root, or an element of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Node {
    Root,
    Element(ObjId),
}

/// What the walk of the structure tree took out.
#[derive(Default)]
struct Untied {
    /// How many object references (`/OBJR`) went.
    references: usize,
    /// The elements of their own it left without kids.
    emptied: Vec<ObjId>,
    /// The nodes whose `/K` lists each element walked: none for an element only the parent tree
    /// or the ID tree leads to.
    parents: HashMap<ObjId, Vec<Node>>,
    /// The `/StructParent` keys of the annotations whose references went.
    keys: HashSet<i64>,
}

impl Document {
    /// Take out of the structure tree what ties it to annotations no page lists any more, once
    /// they are out of the pages (taken out here, or by another engine): each object reference
    /// (`/OBJR`) to such an annotation, the elements that leaves without kids, up the tree but
    /// not its root, each written over with null, and the annotation's entry in the parent tree
    /// (`/ParentTree`). The elements walked are those the root's kids lead to, and those its
    /// parent tree and ID tree lead to. A full save then leaves the annotations out, and what
    /// they hold (a field's value, a comment's text and its author). The annotations the pages
    /// still list, and references to anything but an annotation (a form XObject), stay. A
    /// document without a structure tree, or with nothing to take out, is left as it is. Returns
    /// how many references were taken out.
    ///
    /// The operations of sealwax that take annotations out of pages (flattening, applying an XFDF
    /// over the annotations taken out, redaction, clearing a template, removing signatures,
    /// [`Document::clear_flattened_form`]) call it, so they untie what was taken out before them
    /// too; a caller that takes annotations out by other means calls it before saving.
    ///
    /// # Errors
    /// [`crate::Error::LimitExceeded`] when an object nests deeper than sealwax accepts, or when
    /// the structure tree or its parent tree goes past what sealwax walks (millions of kids, 32
    /// levels): rather than a file saved with references left in it;
    /// [`crate::Error::Timeout`] past the document's deadline.
    pub fn untie_removed_annotations(&mut self) -> Result<usize> {
        let Some(root) = self.node(Node::Root)? else {
            return Ok(0);
        };
        let listed = self.listed_annotations()?;
        let untied = self.untie_elements(&root, &listed)?;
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

    /// Walk the structure tree from its root, `root`, and from the elements its parent tree and
    /// ID tree lead to, and take out of each `/K` the object references to an annotation `listed`
    /// does not hold.
    fn untie_elements(&mut self, root: &Dict, listed: &HashSet<ObjId>) -> Result<Untied> {
        let mut untied = Untied::default();
        let mut walk = Walk::default();
        let mut stack: Vec<(ObjId, Option<Node>)> = self
            .indexed_elements(root)?
            .into_iter()
            .map(|element| (element, None))
            .collect();
        let kids = self.untie_kids(Node::Root, listed, &mut untied, &mut walk)?;
        stack.extend(kids.into_iter().map(|element| (element, Some(Node::Root))));
        while let Some((id, parent)) = stack.pop() {
            self.check_time()?;
            let walked = untied.parents.contains_key(&id);
            let parents = untied.parents.entry(id).or_default();
            if let Some(parent) = parent
                && !parents.contains(&parent)
            {
                parents.push(parent);
            }
            if walked {
                continue;
            }
            let node = Node::Element(id);
            let kids = self.untie_kids(node, listed, &mut untied, &mut walk)?;
            stack.extend(kids.into_iter().map(|element| (element, Some(node))));
        }
        Ok(untied)
    }

    /// The elements of their own the root's parent tree and ID tree lead to, which its kids may
    /// not reach (a tag taken out of the tree, its entries left).
    fn indexed_elements(&mut self, root: &Dict) -> Result<Vec<ObjId>> {
        let mut values = Vec::new();
        if let Some(tree) = root.get(b"ParentTree") {
            values.extend(self.number_tree_values(tree)?);
        }
        if let Some(Object::Dict(tree)) = self.resolved(root.get(b"IDTree"))? {
            let (entries, _) = self.name_tree_entries(tree)?;
            values.extend(entries.into_iter().map(|(_, value)| value));
        }
        let mut elements = Vec::new();
        for value in values {
            let ids: Vec<ObjId> = match self.list_items(&value)? {
                Some(items) => items.iter().filter_map(Object::as_ref_id).collect(),
                None => value.as_ref_id().into_iter().collect(),
            };
            for id in ids {
                if let Some(Object::Dict(dict)) = self.object(id)?
                    && dict.contains_key(b"S")
                {
                    elements.push(id);
                }
            }
        }
        Ok(elements)
    }

    /// Take out of the `/K` of `node` the object references to an annotation `listed` does not
    /// hold: the elements it lists, to walk.
    fn untie_kids(
        &mut self,
        node: Node,
        listed: &HashSet<ObjId>,
        untied: &mut Untied,
        walk: &mut Walk,
    ) -> Result<Vec<ObjId>> {
        let Some(mut dict) = self.node(node)? else {
            return Ok(Vec::new());
        };
        let Some(kids) = dict.get(b"K").cloned() else {
            return Ok(Vec::new());
        };
        let mut drop =
            |doc: &Document, _: &Object, kid: Option<&Dict>| doc.untie(kid, listed, untied);
        let kept = self.kept_kids(&kids, &mut drop, walk)?;
        if kept.changed {
            if kept.kids.is_none()
                && let Node::Element(id) = node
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

    /// Write over with null the elements `untied` left without kids, and take them out of the
    /// `/K` of each parent of theirs, one pass a parent; then the parents that leaves without
    /// kids, up to the root, which stays.
    fn remove_emptied(&mut self, untied: &Untied) -> Result<()> {
        let mut gone = HashSet::new();
        let mut level = untied.emptied.clone();
        while !level.is_empty() {
            for (parent, ids) in self.write_off(&mut level, &mut gone, &untied.parents) {
                self.check_time()?;
                if self.leave_parent(parent, &ids)?
                    && let Node::Element(id) = parent
                {
                    level.push(id);
                }
            }
        }
        Ok(())
    }

    /// Write over with null the elements of `level` not `gone` yet: the elements each of their
    /// `parents` loses.
    fn write_off(
        &mut self,
        level: &mut Vec<ObjId>,
        gone: &mut HashSet<ObjId>,
        parents: &HashMap<ObjId, Vec<Node>>,
    ) -> HashMap<Node, HashSet<ObjId>> {
        let mut left: HashMap<Node, HashSet<ObjId>> = HashMap::new();
        for id in level.drain(..).filter(|id| gone.insert(*id)) {
            self.set_object(id, Object::Null);
            for parent in parents.get(&id).into_iter().flatten() {
                left.entry(*parent).or_default().insert(id);
            }
        }
        left
    }

    /// Take the elements `ids` out of the `/K` of `parent`: whether that leaves it without kids.
    fn leave_parent(&mut self, parent: Node, ids: &HashSet<ObjId>) -> Result<bool> {
        let Some(mut dict) = self.node(parent)? else {
            return Ok(false);
        };
        let Some(kids) = dict.get(b"K").cloned() else {
            return Ok(false);
        };
        let mut drop = |_: &Document, kid: &Object, _: Option<&Dict>| {
            Ok(kid.as_ref_id().is_some_and(|id| ids.contains(&id)))
        };
        let kept = self.kept_kids(&kids, &mut drop, &mut Walk::default())?;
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
        let Some(mut root) = self.node(Node::Root)? else {
            return Ok(());
        };
        let Some(tree) = root.get(b"ParentTree").cloned() else {
            return Ok(());
        };
        let mut entry = |doc: &Document, key: i64, value: &Object| -> Result<bool> {
            Ok(keys.contains(&key) && doc.list_items(value)?.is_none())
        };
        if let Some(tree) = self.number_tree_without(&tree, &mut entry)? {
            root.insert("ParentTree", tree);
            self.store_node(Node::Root, root)?;
        }
        Ok(())
    }

    /// The dictionary of `node`: an element, or the structure tree's root (`/StructTreeRoot` of
    /// the catalog).
    fn node(&self, node: Node) -> Result<Option<Dict>> {
        if let Node::Element(id) = node {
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
    /// or in the catalog).
    fn store_node(&mut self, node: Node, dict: Dict) -> Result<()> {
        if let Node::Element(id) = node {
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
