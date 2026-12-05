//! Number trees (ISO 32000-1, 7.9.7), such as a structure tree's parent tree: their entries read,
//! and taken out.

use std::collections::HashSet;

use crate::document::Document;
use crate::error::{Error, Result};
use crate::object::{Dict, ObjId, Object};

/// How many nodes of a number tree are walked.
const MAX_NODES: usize = 1 << 20;

/// How deep a number tree is followed.
const MAX_DEPTH: usize = 32;

/// What picks the entries of a number tree to take out: from their key and value.
pub(crate) type Entry<'a> = dyn FnMut(&Document, i64, &Object) -> Result<bool> + 'a;

/// What one walk of a number tree went through: how many nodes, and its nodes of their own, each
/// walked once wherever it is listed from.
#[derive(Default)]
struct Walk {
    nodes: usize,
    seen: HashSet<ObjId>,
}

/// What became of a node once entries were taken out.
enum Pruned {
    Unchanged,
    /// A node of its own, written over.
    Written,
    /// A node written in place, rewritten.
    InPlace(Dict),
}

impl Document {
    /// Take out of the number tree under `node` the entries `drop` picks: the node rewritten,
    /// when it is written in place and changed; a node of its own is written over. A node left
    /// without entries or kids goes from its parent's kids, and the `/Limits` of a changed node
    /// are set to the keys it still holds.
    ///
    /// # Errors
    /// [`Error::LimitExceeded`] past [`MAX_NODES`] nodes or [`MAX_DEPTH`] levels;
    /// [`Error::Timeout`] past the document's deadline.
    pub(crate) fn number_tree_without(
        &mut self,
        node: &Object,
        drop: &mut Entry<'_>,
    ) -> Result<Option<Object>> {
        Ok(match self.pruned(node, drop, 0, &mut Walk::default())? {
            Pruned::InPlace(dict) => Some(Object::Dict(dict)),
            Pruned::Unchanged | Pruned::Written => None,
        })
    }

    /// The values of the number tree under `node`, in the order of its nodes; nothing is taken
    /// out.
    ///
    /// # Errors
    /// As [`Document::number_tree_without`].
    pub(crate) fn number_tree_values(&mut self, node: &Object) -> Result<Vec<Object>> {
        let mut values = Vec::new();
        self.number_tree_without(node, &mut |_, _, value| {
            values.push(value.clone());
            Ok(false)
        })?;
        Ok(values)
    }

    fn pruned(
        &mut self,
        node: &Object,
        drop: &mut Entry<'_>,
        depth: usize,
        walk: &mut Walk,
    ) -> Result<Pruned> {
        if depth > MAX_DEPTH {
            return Err(Error::LimitExceeded {
                what: "number_tree_nesting",
            });
        }
        let (id, mut dict) = match node {
            Object::Ref(id) if !walk.seen.insert(*id) => return Ok(Pruned::Unchanged),
            Object::Ref(id) => match self.object(*id)? {
                Some(Object::Dict(dict)) => (Some(*id), dict),
                _ => return Ok(Pruned::Unchanged),
            },
            Object::Dict(dict) => (None, dict.clone()),
            _ => return Ok(Pruned::Unchanged),
        };
        walk.nodes += 1;
        if walk.nodes > MAX_NODES {
            return Err(Error::LimitExceeded {
                what: "number_tree_nodes",
            });
        }
        self.check_time()?;
        let nums = self.nums_without(&mut dict, drop)?;
        let kids = self.kids_without(&mut dict, drop, depth, walk)?;
        if !nums && !kids {
            return Ok(Pruned::Unchanged);
        }
        self.refresh_limits(&mut dict)?;
        Ok(match id {
            Some(id) => {
                self.set_object(id, Object::Dict(dict));
                Pruned::Written
            }
            None => Pruned::InPlace(dict),
        })
    }

    /// Take the entries `drop` picks out of the `/Nums` of the number tree node `node`: whether
    /// one went.
    fn nums_without(&mut self, node: &mut Dict, drop: &mut Entry<'_>) -> Result<bool> {
        let Some(nums) = node.get(b"Nums").cloned() else {
            return Ok(false);
        };
        let Some(items) = self.list_items(&nums)? else {
            return Ok(false);
        };
        let mut kept = Vec::with_capacity(items.len());
        let mut changed = false;
        for pair in items.chunks(2) {
            if let [key, value] = pair
                && let Some(key) = key.as_i64()
                && drop(self, key, value)?
            {
                changed = true;
                continue;
            }
            kept.extend_from_slice(pair);
        }
        if changed {
            self.store_list(node, "Nums", &nums, kept);
        }
        Ok(changed)
    }

    /// Take the entries `drop` picks out of the kids of the number tree node `node`, and the
    /// kids that leaves without entries or kids: whether a kid changed.
    fn kids_without(
        &mut self,
        node: &mut Dict,
        drop: &mut Entry<'_>,
        depth: usize,
        walk: &mut Walk,
    ) -> Result<bool> {
        let Some(kids) = node.get(b"Kids").cloned() else {
            return Ok(false);
        };
        let Some(items) = self.list_items(&kids)? else {
            return Ok(false);
        };
        let mut changed = false;
        let mut left = Vec::with_capacity(items.len());
        for item in items {
            let item = match self.pruned(&item, drop, depth + 1, walk)? {
                Pruned::Unchanged => {
                    left.push(item);
                    continue;
                }
                Pruned::Written => item,
                Pruned::InPlace(dict) => Object::Dict(dict),
            };
            changed = true;
            if !self.holds_nothing(&item)? {
                left.push(item);
            }
        }
        if changed {
            self.store_list(node, "Kids", &kids, left);
        }
        Ok(changed)
    }

    /// Set the `/Limits` of the number tree node `node`, when it has them, to the least and the
    /// greatest key it holds, in its entries and in its kids' limits; taken out when it holds
    /// none.
    fn refresh_limits(&self, node: &mut Dict) -> Result<()> {
        if !node.contains_key(b"Limits") {
            return Ok(());
        }
        let mut keys = Vec::new();
        if let Some(items) = self.items_of(node, b"Nums")? {
            keys.extend(items.iter().step_by(2).filter_map(Object::as_i64));
        }
        for kid in self.items_of(node, b"Kids")?.unwrap_or_default() {
            let Some(Object::Dict(kid)) = self.resolved(Some(&kid))? else {
                continue;
            };
            if let Some(limits) = self.items_of(&kid, b"Limits")? {
                keys.extend(limits.iter().filter_map(Object::as_i64));
            }
        }
        match (keys.iter().min(), keys.iter().max()) {
            (Some(&least), Some(&greatest)) => {
                let limits = vec![Object::Integer(least), Object::Integer(greatest)];
                node.insert("Limits", Object::Array(limits));
            }
            _ => {
                node.remove(b"Limits");
            }
        }
        Ok(())
    }

    /// Whether the number tree node `node` holds neither entries nor kids.
    fn holds_nothing(&self, node: &Object) -> Result<bool> {
        let Some(Object::Dict(node)) = self.resolved(Some(node))? else {
            return Ok(false);
        };
        for key in [&b"Nums"[..], b"Kids"] {
            if self
                .items_of(&node, key)?
                .is_some_and(|items| !items.is_empty())
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The items of the list `node` holds under `key`: an array, or the array it refers to.
    fn items_of(&self, node: &Dict, key: &[u8]) -> Result<Option<Vec<Object>>> {
        match node.get(key) {
            Some(list) => self.list_items(list),
            None => Ok(None),
        }
    }

    /// The items of `list`: an array, or the array it refers to.
    pub(crate) fn list_items(&self, list: &Object) -> Result<Option<Vec<Object>>> {
        Ok(match list {
            Object::Array(items) => Some(items.clone()),
            Object::Ref(id) => match self.object(*id)? {
                Some(Object::Array(items)) => Some(items),
                _ => None,
            },
            _ => None,
        })
    }

    /// Write `items` in place of `list`, the value of `key` in `node`: over the array it refers
    /// to, or in `node`.
    fn store_list(&mut self, node: &mut Dict, key: &str, list: &Object, items: Vec<Object>) {
        match list {
            Object::Ref(id) => self.set_object(*id, Object::Array(items)),
            _ => {
                node.insert(key, Object::Array(items));
            }
        }
    }
}
