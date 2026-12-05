//! Number trees (ISO 32000-1, 7.9.7), such as a structure tree's parent tree: entries taken out.

use crate::document::Document;
use crate::error::Result;
use crate::object::{Dict, Object};

/// How many nodes of a number tree are walked.
const MAX_NODES: usize = 1 << 20;

/// How deep a number tree is followed.
const MAX_DEPTH: usize = 32;

/// What picks the entries of a number tree to take out: from their key and value.
pub(crate) type Entry<'a> = dyn Fn(&Document, i64, &Object) -> Result<bool> + 'a;

impl Document {
    /// Take out of the number tree under `node` the entries `drop` picks: the node rewritten,
    /// when it is written in place and changed; a node of its own is written over.
    pub(crate) fn number_tree_without(
        &mut self,
        node: &Object,
        drop: &Entry<'_>,
    ) -> Result<Option<Object>> {
        let mut budget = MAX_NODES;
        self.without_entries(node, drop, 0, &mut budget)
    }

    fn without_entries(
        &mut self,
        node: &Object,
        drop: &Entry<'_>,
        depth: usize,
        budget: &mut usize,
    ) -> Result<Option<Object>> {
        if depth > MAX_DEPTH || *budget == 0 {
            return Ok(None);
        }
        *budget -= 1;
        self.check_time()?;
        let (id, mut dict) = match node {
            Object::Ref(id) => match self.object(*id)? {
                Some(Object::Dict(dict)) => (Some(*id), dict),
                _ => return Ok(None),
            },
            Object::Dict(dict) => (None, dict.clone()),
            _ => return Ok(None),
        };
        let nums = self.nums_without(&mut dict, drop)?;
        let kids = self.kids_without(&mut dict, drop, depth, budget)?;
        if !nums && !kids {
            return Ok(None);
        }
        Ok(match id {
            Some(id) => {
                self.set_object(id, Object::Dict(dict));
                None
            }
            None => Some(Object::Dict(dict)),
        })
    }

    /// Take the entries `drop` picks out of the `/Nums` of the number tree node `node`: whether
    /// one went.
    fn nums_without(&mut self, node: &mut Dict, drop: &Entry<'_>) -> Result<bool> {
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

    /// Take the entries `drop` picks out of the kids of the number tree node `node`: whether a
    /// kid written in place changed.
    fn kids_without(
        &mut self,
        node: &mut Dict,
        drop: &Entry<'_>,
        depth: usize,
        budget: &mut usize,
    ) -> Result<bool> {
        let Some(kids) = node.get(b"Kids").cloned() else {
            return Ok(false);
        };
        let Some(mut items) = self.list_items(&kids)? else {
            return Ok(false);
        };
        let mut changed = false;
        for item in &mut items {
            if let Some(kid) = self.without_entries(&item.clone(), drop, depth + 1, budget)? {
                *item = kid;
                changed = true;
            }
        }
        if changed {
            self.store_list(node, "Kids", &kids, items);
        }
        Ok(changed)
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
