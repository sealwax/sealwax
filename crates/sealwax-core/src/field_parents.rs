//! What a field reads up its `/Parent` chain (ISO 32000-1, 12.7.3.1): an entry its parents hand
//! down, and its full name. This is how a reader that starts from a widget on a page reads the
//! field it shows; the field tree read from the form's `/Fields` down is
//! [`Document::field_nodes`].

use crate::document::Document;
use crate::error::Result;
use crate::field_tree::MAX_DEPTH;
use crate::object::{Dict, Object};
use crate::text::decode_text_string;

impl Document {
    /// The entry `key` of the field or widget `node`, or of the nearest of its parents
    /// (`/Parent`) that has it, resolved: what the field hands down, as its type (`/FT`), its
    /// flags (`/Ff`) or its value (`/V`). `None` when none of `node` and its first 32 parents has
    /// it.
    ///
    /// # Errors
    /// An object sealwax cannot read.
    pub fn inherited_entry(&self, node: &Dict, key: &[u8]) -> Result<Option<Object>> {
        let mut current = node.clone();
        for _ in 0..=MAX_DEPTH {
            if let Some(value) = current.get(key) {
                return match value {
                    Object::Ref(id) => self.object(*id),
                    other => Ok(Some(other.clone())),
                };
            }
            match self.parent_of(&current)? {
                Some(parent) => current = parent,
                None => return Ok(None),
            }
        }
        Ok(None)
    }

    /// The full name of the field the field or widget `node` belongs to, read up its `/Parent`
    /// chain: the partial names (`/T`) of `node` and its first 32 parents from the top down, each
    /// decoded as the text string it is, joined by periods.
    ///
    /// # Errors
    /// An object sealwax cannot read.
    pub fn field_full_name(&self, node: &Dict) -> Result<String> {
        let mut parts = Vec::new();
        let mut current = node.clone();
        for _ in 0..=MAX_DEPTH {
            if let Some(Object::String(part)) = current.get(b"T") {
                parts.push(decode_text_string(part));
            }
            match self.parent_of(&current)? {
                Some(parent) => current = parent,
                None => break,
            }
        }
        parts.reverse();
        Ok(parts.join("."))
    }

    /// The dictionary the `/Parent` of `node` is or refers to (a stream's dictionary for a
    /// stream).
    fn parent_of(&self, node: &Dict) -> Result<Option<Dict>> {
        let parent = match node.get(b"Parent") {
            Some(Object::Ref(id)) => self.object(*id)?,
            Some(other) => Some(other.clone()),
            None => None,
        };
        Ok(match parent {
            Some(Object::Dict(dict)) => Some(dict),
            Some(Object::Stream(stream)) => Some(stream.dict),
            _ => None,
        })
    }
}
