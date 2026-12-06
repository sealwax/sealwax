//! What a document says about itself and how it is navigated: metadata, outline and links.

use std::collections::BTreeMap;

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyDict;

use crate::document::Document;
use crate::errors::run;

/// What an encryption allows, as `metadata()` gives it: None when it gives no permissions.
fn permissions<'py>(
    py: Python<'py>,
    encryption: &pdf::Encryption,
) -> PyResult<Option<Bound<'py, PyDict>>> {
    let (Some(flags), Some(fill_forms)) =
        (encryption.permissions, encryption.allows_filling_forms())
    else {
        return Ok(None);
    };
    let allowed = PyDict::new(py);
    allowed.set_item("flags", flags)?;
    allowed.set_item("revision", encryption.revision)?;
    allowed.set_item("fill_forms", fill_forms)?;
    Ok(Some(allowed))
}

#[pymethods]
impl Document {
    /// Replace the outline (bookmarks) by `entries`, (level, title, page number from 1 or None)
    /// in the order a reader lists them, as `outline` gives them back: levels from 1, each at
    /// most one deeper than the one before. Each leads to its page, all shown open; an empty
    /// list removes the outline. `ValueError` for a level or a page it cannot take.
    fn set_outline(
        &mut self,
        py: Python<'_>,
        entries: Vec<(usize, String, Option<usize>)>,
    ) -> PyResult<()> {
        let mut outline = Vec::with_capacity(entries.len());
        for (level, title, page_number) in entries {
            let page_index = match page_number {
                Some(0) => return Err(PyValueError::new_err("page numbers start at 1")),
                Some(number) => Some(number - 1),
                None => None,
            };
            outline.push(pdf::NewOutlineEntry {
                level,
                title,
                page_index,
                top: None,
            });
        }
        let inner = &mut self.inner;
        run(py, || Ok(inner.set_outline(&outline)?))
    }

    /// Replace the document information by `entries` (`Title`, `Author`, `CreationDate` as PDF
    /// writes dates, "D:20240131120000Z", any other), each written as a text string; an empty
    /// dict removes it. `ValueError` for an empty key.
    fn set_info(&mut self, py: Python<'_>, entries: BTreeMap<String, String>) -> PyResult<()> {
        let inner = &mut self.inner;
        run(py, || Ok(inner.set_info(&entries)?))
    }

    /// Make `packet` the document's XMP metadata, as given: what `metadata` reads its PDF/A
    /// claim from.
    fn set_xmp(&mut self, py: Python<'_>, packet: Vec<u8>) -> PyResult<()> {
        let inner = &mut self.inner;
        run(py, || Ok(inner.set_xmp(&packet)?))
    }

    /// The outline (bookmarks), flat and depth first: each entry a dict with `level` (from 1),
    /// `title` (decoded) and `page_number` (from 1), None when the entry leads to no page of this
    /// document (another kind of action, a destination missing or broken): never a guess.
    /// Named destinations are resolved; a cyclic outline ends where it loops.
    fn outline<'py>(&self, py: Python<'py>) -> PyResult<Vec<Bound<'py, PyDict>>> {
        let inner = &self.inner;
        let entries = run(py, || Ok(inner.outline()?))?;
        entries
            .into_iter()
            .map(|entry| {
                let dict = PyDict::new(py);
                dict.set_item("level", entry.level)?;
                dict.set_item("title", entry.title)?;
                dict.set_item("page_number", entry.page_index.map(|index| index + 1))?;
                Ok(dict)
            })
            .collect()
    }

    /// The links of page `page_index` (from 0), in the order of its annotations: each a dict with
    /// `rect` (x1, y1, x2, y2, in its default user space) and where it leads, `kind`: "page"
    /// (`page_number`, from 1), "uri" (`uri`), "file" (`file`, and `page_number` there when its
    /// destination gives one), "named" (`name`: "NextPage", "PrevPage"...) or "unknown" (`name`:
    /// the action's type, None for a destination missing or broken). Never a guess.
    fn links<'py>(&self, py: Python<'py>, page_index: usize) -> PyResult<Vec<Bound<'py, PyDict>>> {
        let inner = &self.inner;
        let links = run(py, || Ok(inner.links(page_index)?))?;
        links
            .into_iter()
            .map(|link| {
                let dict = PyDict::new(py);
                let r = link.rect;
                dict.set_item("rect", (r.x1, r.y1, r.x2, r.y2))?;
                let (kind, page, uri, file, name) = match link.target {
                    pdf::LinkTarget::Page(index) => ("page", Some(index + 1), None, None, None),
                    pdf::LinkTarget::Uri(uri) => ("uri", None, Some(uri), None, None),
                    pdf::LinkTarget::File { name, page_index } => {
                        ("file", page_index.map(|i| i + 1), None, Some(name), None)
                    }
                    pdf::LinkTarget::Named(name) => ("named", None, None, None, Some(name)),
                    pdf::LinkTarget::Unknown { action } => ("unknown", None, None, None, action),
                    _ => ("unknown", None, None, None, None),
                };
                dict.set_item("kind", kind)?;
                dict.set_item("page_number", page)?;
                dict.set_item("uri", uri)?;
                dict.set_item("file", file)?;
                dict.set_item("name", name)?;
                Ok(dict)
            })
            .collect()
    }

    /// What the document says about itself, never failing (an entry that cannot be read is left
    /// out): `version` ("1.7"), `encrypted` (also when no password is needed to open it),
    /// `encryption` (how, as PyMuPDF describes it: "Standard V5 R6 256-bit AES"; None when not
    /// encrypted), `permissions` (what the issuer allows who opens it without the owner's
    /// password: a dict of `flags`, the `/P` integer, signed, a bit a permission; `revision`,
    /// `/R`, which gives the bits their meaning; and `fill_forms`, whether filling its form is
    /// allowed, by bit 32 in every revision or bit 256 from revision 3. None when the document
    /// is not encrypted, and when its `/Encrypt` dictionary or its `/P` does not read: see
    /// `encrypted`),
    /// `linearized`, `has_forms` (a field at least), `has_signatures` (a signature field, signed
    /// or not), `signed_signature_fields` (how many of them hold a signature, their own or a
    /// parent's, on the document as it stands: not verified),
    /// `pdfa` (the part and conformance its XMP claims, "3A", or None), and `info`, the
    /// document information's text entries (`Title`, `Author`, `CreationDate` as written...).
    fn metadata<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let inner = &self.inner;
        let metadata = py.detach(|| inner.metadata());
        let dict = PyDict::new(py);
        dict.set_item("version", metadata.version)?;
        dict.set_item("encrypted", metadata.encrypted)?;
        dict.set_item(
            "encryption",
            metadata.encryption.as_ref().map(|e| e.description()),
        )?;
        let allowed = match metadata.encryption.as_ref() {
            Some(encryption) => permissions(py, encryption)?,
            None => None,
        };
        dict.set_item("permissions", allowed)?;
        dict.set_item("linearized", metadata.linearized)?;
        dict.set_item("has_forms", metadata.has_forms)?;
        dict.set_item("has_signatures", metadata.has_signatures)?;
        dict.set_item("signed_signature_fields", metadata.signed_signature_fields)?;
        dict.set_item("pdfa", metadata.pdfa)?;
        dict.set_item("info", metadata.info)?;
        Ok(dict)
    }
}
