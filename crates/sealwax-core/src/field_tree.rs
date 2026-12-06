//! The field tree of a document's interactive form (ISO 32000-1, 12.7.3.1), walked from the
//! form's `/Fields` down through `/Kids`, each object once: its nodes, what each has of its own,
//! and what a parent hands down to its kids.

use std::collections::HashSet;

use crate::document::Document;
use crate::error::{Error, Result};
use crate::object::{Dict, ObjId, Object};
use crate::text::decode_text_string;

/// How deep the field tree is followed.
pub(crate) const MAX_DEPTH: usize = 32;

/// How many nodes of the field tree are walked.
const MAX_NODES: usize = 100_000;

/// How many bytes the full names of the fields read take, all together.
const MAX_NAME_BYTES: usize = 1 << 24;

/// A field of the form's field tree, terminal or not.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct FieldNode {
    /// Its full name: the partial names (`/T`) from the top of the form down, joined by dots;
    /// empty for a node with no partial name, of its own or above it.
    pub name: String,
    /// Its object, when it is one of its own.
    pub id: Option<ObjId>,
    /// None of its kids met for the first time is a field (a partial name, a type or kids of its
    /// own): it holds a value, and its widgets show it.
    pub terminal: bool,
    /// Its kids that are widgets (`/Subtype /Widget`, not fields) and objects of their own. A
    /// field merged with its widget is its own [`FieldNode::id`].
    pub widgets: Vec<ObjId>,
}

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
    /// None of its kids met for the first time is a field.
    terminal: bool,
    /// Its kids that are widgets, objects of their own.
    pub(crate) widgets: Vec<ObjId>,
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

/// The kids of a node of the field tree met for the first time: those that are fields, and the
/// objects of the others, its widgets.
#[derive(Default)]
struct Kids {
    fields: Vec<(Dict, Option<ObjId>)>,
    widgets: Vec<ObjId>,
}

/// The objects the walk of the field tree went through: nodes and widgets, and arrays of kids.
#[derive(Default)]
struct Seen {
    nodes: HashSet<ObjId>,
    arrays: HashSet<ObjId>,
}

impl Document {
    /// Every field of the form's field tree, terminal or not, from its `/Fields` down, each
    /// object once: the walk [`Document::signature_fields`] reads, as the document stands.
    ///
    /// # Errors
    /// [`crate::Error::LimitExceeded`] for a field tree deeper than 32 levels, of more than
    /// 100,000 nodes, or whose full names take more than 16 MiB; the error of an object sealwax
    /// cannot read: a field is never left out unsaid. [`crate::Error::Timeout`] past the
    /// document's deadline.
    pub fn field_nodes(&self) -> Result<Vec<FieldNode>> {
        let (nodes, _) = self.field_tree()?.read_in_full()?;
        let mut found = Vec::with_capacity(nodes.len());
        let mut names = NameBudget::default();
        for (index, node) in nodes.iter().enumerate() {
            self.check_time()?;
            found.push(FieldNode {
                name: names.name(&nodes, index)?,
                id: node.id,
                terminal: node.terminal,
                widgets: node.widgets.clone(),
            });
        }
        Ok(found)
    }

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
            let Kids { fields, widgets } = self.field_kids(&dict, &mut seen, &mut tree);
            let index = tree.add(id, parent, &dict, fields.is_empty(), widgets);
            if fields.is_empty() {
                tree.met.push(Met::Field(index));
            } else if depth >= MAX_DEPTH {
                tree.met
                    .push(Met::Unread(Error::LimitExceeded { what: "field_tree" }));
            } else {
                stack.extend(
                    fields
                        .into_iter()
                        .map(|(kid, kid_id)| (kid, kid_id, Some(index), depth + 1)),
                );
            }
        }
        Ok(tree)
    }

    /// The kids of the field tree node `node` that the walk meets for the first time, split
    /// into fields ([`is_field`]) and widgets (`/Subtype /Widget`, objects of their own); what
    /// cannot be read is met as unread in `tree`.
    fn field_kids(&self, node: &Dict, seen: &mut Seen, tree: &mut FieldTree) -> Kids {
        let mut kids = Kids::default();
        let items = match node.get(b"Kids") {
            Some(Object::Ref(id)) if !seen.arrays.insert(*id) => return kids,
            items => items,
        };
        let items = match self.resolved(items) {
            Ok(Some(Object::Array(items))) => items,
            Ok(_) => return kids,
            Err(error) => {
                tree.met.push(Met::Unread(error));
                return kids;
            }
        };
        for item in &items {
            match self.unseen(item, seen) {
                Ok(Some((kid, id))) if is_field(&kid) => {
                    kids.fields.push((kid, id));
                }
                Ok(Some((kid, Some(id))))
                    if kid.get(b"Subtype").and_then(Object::as_name) == Some(b"Widget") =>
                {
                    kids.widgets.push(id);
                }
                Ok(_) => {}
                Err(error) => tree.met.push(Met::Unread(error)),
            }
        }
        kids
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
    /// Its nodes and its terminal fields, in the order the walk met them, or the first thing the
    /// walk could not read.
    pub(crate) fn read_in_full(self) -> Result<(Vec<Node>, Vec<usize>)> {
        let mut fields = Vec::new();
        for met in self.met {
            match met {
                Met::Field(index) => fields.push(index),
                Met::Unread(error) => return Err(error),
            }
        }
        Ok((self.nodes, fields))
    }

    /// Keep the node `dict` (object `id`) under `parent`: what it has of its own, whether it is
    /// terminal, and its widgets.
    fn add(
        &mut self,
        id: Option<ObjId>,
        parent: Option<usize>,
        dict: &Dict,
        terminal: bool,
        widgets: Vec<ObjId>,
    ) -> usize {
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
            terminal,
            widgets,
        });
        self.nodes.len() - 1
    }
}

/// The full names read from a field tree, counted against what sealwax keeps.
#[derive(Default)]
pub(crate) struct NameBudget(usize);

impl NameBudget {
    /// The full name of the node `index` of `nodes`, counted: refused once the names read take
    /// more than 16 MiB.
    pub(crate) fn name(&mut self, nodes: &[Node], index: usize) -> Result<String> {
        let name = full_name(nodes, index);
        self.0 = self.0.saturating_add(name.len());
        if self.0 > MAX_NAME_BYTES {
            return Err(Error::LimitExceeded {
                what: "field_names",
            });
        }
        Ok(name)
    }
}

/// Whether the kid `kid` of a node of the field tree is a field rather than a widget: it has a
/// partial name (`/T`), a type (`/FT`) or kids (`/Kids`) of its own. A field with neither name nor
/// type still holds the fields under it.
fn is_field(kid: &Dict) -> bool {
    kid.contains_key(b"T") || kid.contains_key(b"FT") || kid.contains_key(b"Kids")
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
