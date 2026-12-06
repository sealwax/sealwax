//! What a field reads up its `/Parent` chain (ISO 32000-1, 12.7.3.1): an entry its parents hand
//! down, and its full name. This is how a reader that starts from a widget on a page reads the
//! field it shows; the field tree read from the form's `/Fields` down is
//! [`Document::field_nodes`]. Whether a name is taken reads both.

use crate::document::Document;
use crate::error::Result;
use crate::field_tree::MAX_DEPTH;
use crate::object::{Dict, Object};
use crate::text::decode_text_string;

/// How many parents a field or widget's chain is followed through: up to the top of a field tree
/// as deep as it is walked, from a widget under its deepest field.
const MAX_PARENTS: usize = MAX_DEPTH + 1;

impl Document {
    /// The entry `key` of the field or widget `node`, or of the nearest of its parents
    /// (`/Parent`) that has it, resolved: what the field hands down, as its type (`/FT`), its
    /// flags (`/Ff`) or its value (`/V`). `None` when none of `node` and its first 33 parents has
    /// it. A stream is read without its data.
    ///
    /// # Errors
    /// An object sealwax cannot read.
    pub fn inherited_entry(&self, node: &Dict, key: &[u8]) -> Result<Option<Object>> {
        let mut current = node.clone();
        for _ in 0..=MAX_PARENTS {
            if let Some(value) = current.get(key) {
                return self.resolved(Some(value));
            }
            match self.resolved_dict(current.get(b"Parent"))? {
                Some(parent) => current = parent,
                None => return Ok(None),
            }
        }
        Ok(None)
    }

    /// Whether the form has a field named `name`, or fields under it (`name.` and more): in its
    /// field tree ([`Document::field_nodes`]), or as the field of a widget on a page, read up its
    /// `/Parent` chain ([`Document::field_full_name`]); the first `max_annotations` annotations
    /// of each page are read.
    ///
    /// # Errors
    /// As [`Document::field_nodes`].
    pub fn field_name_taken(&self, name: &str) -> Result<bool> {
        let taken = |existing: &str| {
            existing == name
                || existing
                    .strip_prefix(name)
                    .is_some_and(|rest| rest.starts_with('.'))
        };
        if self.field_nodes()?.iter().any(|node| taken(&node.name)) {
            return Ok(true);
        }
        let max = usize::try_from(self.limits().max_annotations).unwrap_or(usize::MAX);
        for page in self.page_ids().into_iter().flatten() {
            self.check_time()?;
            let Some((annotations, _)) = self.page_annotations(page)? else {
                continue;
            };
            for annotation in annotations.iter().take(max) {
                if let Some(widget) = self.annotation(annotation)?
                    && widget.get(b"Subtype").and_then(Object::as_name) == Some(b"Widget")
                    && taken(&self.field_full_name(&widget)?)
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// The full name of the field the field or widget `node` belongs to, read up its `/Parent`
    /// chain: the partial names (`/T`) of `node` and its first 33 parents from the top down, each
    /// decoded as the text string it is, joined by periods.
    ///
    /// # Errors
    /// An object sealwax cannot read.
    pub fn field_full_name(&self, node: &Dict) -> Result<String> {
        let mut parts = Vec::new();
        let mut current = node.clone();
        for _ in 0..=MAX_PARENTS {
            if let Some(Object::String(part)) = current.get(b"T") {
                parts.push(decode_text_string(part));
            }
            match self.resolved_dict(current.get(b"Parent"))? {
                Some(parent) => current = parent,
                None => break,
            }
        }
        parts.reverse();
        Ok(parts.join("."))
    }
}
