//! The field tree of a document's interactive form (ISO 32000-1, 12.7.3.1), walked from the
//! form's `/Fields` down through `/Kids`, each object once: its nodes, what each has of its own,
//! and what a parent hands down to its kids.

use std::collections::HashSet;

use crate::document::Document;
use crate::error::{Error, Result};
use crate::object::{Dict, ObjId, Object};
use crate::text::decode_text_string;

/// How deep the field tree is followed.
const MAX_DEPTH: usize = 32;

/// How many nodes of the field tree are walked.
const MAX_NODES: usize = 100_000;

/// A node of the field tree, as the walk keeps it: what it has of its own, and its parent. What a
/// parent hands down is read up the chain, never copied into its kids.
pub(crate) struct Node {
    pub(crate) id: Option<ObjId>,
    pub(crate) parent: Option<usize>,
    /// Its partial name (`/T`).
    partial: Option<Vec<u8>>,
    /// Whether its type of its own (`/FT`), when it has one, is `/Sig`.
    signature_type: Option<bool>,
    /// Its value of its own (`/V`), as written.
    pub(crate) value: Option<Object>,
}

/// What the walk of the field tree met: a terminal field (its node), or something it could not
/// read, whose kids it left.
pub(crate) enum Met {
    Field(usize),
    Unread(Error),
}

/// The field tree as walked, each object once: its nodes, and what the walk met.
#[derive(Default)]
pub(crate) struct FieldTree {
    pub(crate) nodes: Vec<Node>,
    pub(crate) met: Vec<Met>,
}

/// A node to visit: its dictionary and object, its parent, its depth.
type Pending = (Dict, Option<ObjId>, Option<usize>, usize);

/// The objects the walk of the field tree went through: nodes and widgets, and arrays of kids.
#[derive(Default)]
struct Seen {
    nodes: HashSet<ObjId>,
    arrays: HashSet<ObjId>,
}

impl Document {
    /// The field tree of the form, each object once, and its terminal fields. A node that still
    /// has fields for kids past 32 levels, the nodes past 100,000, and what cannot be read are
    /// met as unread.
    pub(crate) fn field_tree(&self) -> Result<FieldTree> {
        let mut tree = FieldTree::default();
        let Some(acroform) = self.acroform()? else {
            return Ok(tree);
        };
        let Some(Object::Array(top)) = self.resolved(acroform.get(b"Fields"))? else {
            return Ok(tree);
        };
        let mut seen = Seen::default();
        let mut stack: Vec<Pending> = Vec::new();
        for item in &top {
            match self.unseen(item, &mut seen) {
                Ok(Some((dict, id))) => stack.push((dict, id, None, 0)),
                Ok(None) => {}
                Err(error) => tree.met.push(Met::Unread(error)),
            }
        }
        while let Some((dict, id, parent, depth)) = stack.pop() {
            if tree.nodes.len() >= MAX_NODES {
                tree.met
                    .push(Met::Unread(Error::LimitExceeded { what: "field_tree" }));
                break;
            }
            let index = tree.add(id, parent, &dict);
            let kids = self.field_kids(&dict, &mut seen, &mut tree);
            if kids.is_empty() {
                tree.met.push(Met::Field(index));
            } else if depth >= MAX_DEPTH {
                tree.met
                    .push(Met::Unread(Error::LimitExceeded { what: "field_tree" }));
            } else {
                stack.extend(
                    kids.into_iter()
                        .map(|(kid, kid_id)| (kid, kid_id, Some(index), depth + 1)),
                );
            }
        }
        Ok(tree)
    }

    /// The kids of the field tree node `node` that are fields, a partial name (`/T`) or a type
    /// (`/FT`) of their own, and that the walk meets for the first time; what cannot be read is
    /// met as unread in `tree`.
    fn field_kids(
        &self,
        node: &Dict,
        seen: &mut Seen,
        tree: &mut FieldTree,
    ) -> Vec<(Dict, Option<ObjId>)> {
        let kids = match node.get(b"Kids") {
            Some(Object::Ref(id)) if !seen.arrays.insert(*id) => return Vec::new(),
            kids => kids,
        };
        let items = match self.resolved(kids) {
            Ok(Some(Object::Array(items))) => items,
            Ok(_) => return Vec::new(),
            Err(error) => {
                tree.met.push(Met::Unread(error));
                return Vec::new();
            }
        };
        let mut fields = Vec::new();
        for item in &items {
            match self.unseen(item, seen) {
                Ok(Some((kid, id))) if kid.contains_key(b"T") || kid.contains_key(b"FT") => {
                    fields.push((kid, id));
                }
                Ok(_) => {}
                Err(error) => tree.met.push(Met::Unread(error)),
            }
        }
        fields
    }

    /// The dictionary `item` is, or refers to, with its object, unless the walk went through
    /// that object already.
    fn unseen(&self, item: &Object, seen: &mut Seen) -> Result<Option<(Dict, Option<ObjId>)>> {
        match item {
            Object::Ref(id) if !seen.nodes.insert(*id) => Ok(None),
            Object::Ref(id) => Ok(self
                .resolved_dict(Some(item))?
                .map(|dict| (dict, Some(*id)))),
            Object::Dict(dict) => Ok(Some((dict.clone(), None))),
            _ => Ok(None),
        }
    }

    /// The form of the document (`/AcroForm` of the catalog), when it is a dictionary.
    pub(crate) fn acroform(&self) -> Result<Option<Dict>> {
        let Some(Object::Dict(catalog)) = self.object(self.catalog_id())? else {
            return Ok(None);
        };
        self.resolved_dict(catalog.get(b"AcroForm"))
    }
}

impl FieldTree {
    /// Keep the node `dict` (object `id`) under `parent`: what it has of its own.
    fn add(&mut self, id: Option<ObjId>, parent: Option<usize>, dict: &Dict) -> usize {
        self.nodes.push(Node {
            id,
            parent,
            partial: dict
                .get(b"T")
                .and_then(Object::as_string)
                .map(<[u8]>::to_vec),
            signature_type: dict
                .get(b"FT")
                .and_then(Object::as_name)
                .map(|name| name == b"Sig"),
            value: dict.get(b"V").cloned(),
        });
        self.nodes.len() - 1
    }
}

/// What the node `index` has of its own, or the first of its parents has, as `get` reads it.
pub(crate) fn handed_down<'a, T: ?Sized>(
    nodes: &'a [Node],
    index: usize,
    get: impl Fn(&'a Node) -> Option<&'a T>,
) -> Option<&'a T> {
    let mut current = nodes.get(index);
    while let Some(node) = current {
        if let Some(found) = get(node) {
            return Some(found);
        }
        current = node.parent.and_then(|parent| nodes.get(parent));
    }
    None
}

/// Whether the node `index` is a signature field: its type, its own or handed down, is `/Sig`.
pub(crate) fn is_signature(nodes: &[Node], index: usize) -> bool {
    handed_down(nodes, index, |node| node.signature_type.as_ref()) == Some(&true)
}

/// The full name of the node `index`: the partial names (`/T`) from the top down, joined by dots.
pub(crate) fn full_name(nodes: &[Node], index: usize) -> String {
    let mut parts = Vec::new();
    let mut current = nodes.get(index);
    while let Some(node) = current {
        if let Some(partial) = &node.partial {
            parts.push(decode_text_string(partial));
        }
        current = node.parent.and_then(|parent| nodes.get(parent));
    }
    parts.reverse();
    parts.join(".")
}
