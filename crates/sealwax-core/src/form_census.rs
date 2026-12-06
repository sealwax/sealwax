//! What a document's interactive form holds, counted: its fields, and which of its signature
//! fields are signed. One rule says that a signature field is signed, read by the census, the
//! metadata, and the crates that verify, sign over and remove signatures.

use std::collections::HashSet;

use crate::document::Document;
use crate::error::{Error, Result};
use crate::object::{Dict, ObjId, Object};
use crate::text::decode_text_string;

/// How deep the field tree is followed.
const MAX_DEPTH: usize = 32;

/// How many nodes of the field tree are walked.
const MAX_NODES: usize = 100_000;

/// How many bytes the full names of the signature fields take, all together.
const MAX_NAME_BYTES: usize = 1 << 24;

/// Interactive form facts.
#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Form {
    /// The catalog has an `/AcroForm`.
    pub acroform: bool,
    /// Terminal fields.
    pub fields: usize,
    /// `/NeedAppearances true`.
    pub need_appearances: bool,
    /// An `/XFA` entry is present.
    pub xfa: bool,
    /// Signature fields that hold a signature: their value, or the one a parent hands down to
    /// them, is a signature dictionary.
    pub signed_signature_fields: usize,
    /// Signature fields left empty.
    pub empty_signature_fields: usize,
}

/// A signature field of the form, and the signature it holds.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct SignatureField {
    /// Its full name: the partial names (`/T`) from the top of the form down, joined by dots.
    pub name: String,
    /// Its object, when it is one of its own.
    pub id: Option<ObjId>,
    /// The signature dictionary it holds: its value, or the one a parent hands down to it, when
    /// that is a dictionary; `None` for a field left empty.
    pub signature: Option<Dict>,
    /// The object of that signature dictionary, when it is one of its own.
    pub signature_id: Option<ObjId>,
}

/// A node of the field tree, as the walk keeps it: what it has of its own, and its parent. What a
/// parent hands down is read up the chain, never copied into its kids.
struct Node {
    id: Option<ObjId>,
    parent: Option<usize>,
    /// Its partial name (`/T`).
    partial: Option<Vec<u8>>,
    /// Whether its type of its own (`/FT`), when it has one, is `/Sig`.
    signature_type: Option<bool>,
    /// Its value of its own (`/V`), as written.
    value: Option<Object>,
}

/// What the walk of the field tree met: a terminal field (its node), or something it could not
/// read, whose kids it left.
enum Met {
    Field(usize),
    Unread(Error),
}

/// The field tree as walked, each object once: its nodes, and what the walk met.
#[derive(Default)]
struct FieldTree {
    nodes: Vec<Node>,
    met: Vec<Met>,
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
    /// The signature fields of the form (`/FT /Sig`, their own or handed down) that are
    /// terminal: none of their kids is a field, with a partial name (`/T`) or a type (`/FT`) of
    /// its own, met for the first time. Each comes with the signature it holds: its value
    /// (`/V`), or the one a parent hands down to it, when that is a dictionary. A value of its
    /// own, of any kind, replaces the one a parent hands down. The field tree is read as the
    /// document stands, changes made to it included, each object once.
    ///
    /// This is the rule sealwax reads wherever a signature field counts as signed: the census,
    /// the metadata, verifying and removing signatures, refusing a certification over a
    /// signature.
    ///
    /// # Errors
    /// [`crate::Error::LimitExceeded`] for a field tree deeper than 32 levels, of more than
    /// 100,000 nodes, or whose names take more than 16 MiB, and for an object sealwax cannot
    /// read: a signature field is never left out unsaid. [`crate::Error::Timeout`] past the
    /// document's deadline.
    pub fn signature_fields(&self) -> Result<Vec<SignatureField>> {
        let FieldTree { nodes, met } = self.field_tree()?;
        let mut found = Vec::new();
        let mut name_bytes = 0usize;
        for met in met {
            self.check_time()?;
            let index = match met {
                Met::Field(index) => index,
                Met::Unread(error) => return Err(error),
            };
            if !is_signature(&nodes, index) {
                continue;
            }
            let name = full_name(&nodes, index);
            name_bytes = name_bytes.saturating_add(name.len());
            if name_bytes > MAX_NAME_BYTES {
                return Err(Error::LimitExceeded {
                    what: "field_names",
                });
            }
            let value = handed_down(&nodes, index, |node| node.value.as_ref());
            let signature = self.resolved_dict(value)?;
            let signature_id = value
                .and_then(Object::as_ref_id)
                .filter(|_| signature.is_some());
            let id = nodes.get(index).and_then(|node| node.id);
            found.push(SignatureField {
                name,
                id,
                signature,
                signature_id,
            });
        }
        Ok(found)
    }

    /// What the form holds, counted on the document as it stands: what cannot be read is left
    /// out, the rest is counted, whatever the deadline.
    pub(crate) fn form_facts(&self) -> Form {
        let Ok(Some(acroform)) = self.acroform() else {
            return Form::default();
        };
        let need_appearances = self.resolved(acroform.get(b"NeedAppearances"));
        let mut form = Form {
            acroform: true,
            need_appearances: matches!(need_appearances, Ok(Some(Object::Bool(true)))),
            xfa: acroform.contains_key(b"XFA"),
            ..Form::default()
        };
        let Ok(FieldTree { nodes, met }) = self.field_tree() else {
            return form;
        };
        for met in met {
            let Met::Field(index) = met else {
                continue;
            };
            form.fields += 1;
            if !is_signature(&nodes, index) {
                continue;
            }
            let value = handed_down(&nodes, index, |node| node.value.as_ref());
            match self.resolved_dict(value) {
                Ok(Some(_)) => form.signed_signature_fields += 1,
                _ => form.empty_signature_fields += 1,
            }
        }
        form
    }

    /// The field tree of the form, each object once, and its terminal fields. A node that still
    /// has fields for kids past 32 levels, the nodes past 100,000, and what cannot be read are
    /// met as unread.
    fn field_tree(&self) -> Result<FieldTree> {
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
    fn acroform(&self) -> Result<Option<Dict>> {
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
fn handed_down<'a, T: ?Sized>(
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
fn is_signature(nodes: &[Node], index: usize) -> bool {
    handed_down(nodes, index, |node| node.signature_type.as_ref()) == Some(&true)
}

/// The full name of the node `index`: the partial names (`/T`) from the top down, joined by dots.
fn full_name(nodes: &[Node], index: usize) -> String {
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
