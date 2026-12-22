mod checks;
mod direct;
mod objects;
mod pages;
mod shared;
mod strays;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::ops::RangeInclusive;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use hayro_syntax::object::{Dict, ObjectIdentifier};
use hayro_syntax::{LoadPdfError, Pdf};

use crate::error::{Error, Result};
use crate::geometry::{PageGeometry, Rect, Rotation};
use crate::limits::{Limits, check_opening};
use crate::object::{ObjId, Object, StreamData};
use crate::save::{self, SaveOptions};
use crate::trailer::BaseTrailer;

use self::direct::Direct;

pub(crate) use pages::{page_boxes, page_geometry};
pub(crate) use shared::SharedResources;
pub(crate) use strays::Strays;

/// The highest object number sealwax gives a new object: the number of indirect objects PDF
/// readers commonly accept (ISO 32000-1, annex C). A file may define higher ones.
pub const MAX_OBJECT_NUMBER: u32 = 8_388_607;

/// Default ceiling on the size of a document handed to [`Document::open`].
const DEFAULT_MAX_FILE_BYTES: usize = 512 * 1024 * 1024;

/// How to open a document.
#[derive(Debug, Clone)]
pub struct OpenOptions {
    password: String,
    refuse_encrypted: bool,
    page_count: Option<RangeInclusive<usize>>,
    max_file_bytes: usize,
    limits: Limits,
}

impl Default for OpenOptions {
    fn default() -> Self {
        Self {
            password: String::new(),
            refuse_encrypted: false,
            page_count: None,
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
            limits: Limits::default(),
        }
    }
}

impl OpenOptions {
    /// The user or owner password. Documents encrypted with an empty user password open without
    /// one, as they do in every viewer, and with any: opening one does not tell that `password`
    /// is its own.
    pub fn password(mut self, password: impl Into<String>) -> Self {
        self.password = password.into();
        self
    }

    /// Refuse an encrypted document ([`Error::Encrypted`]), even one that opens without a
    /// password (an owner password only): sealwax writes documents unencrypted, so a copy of it
    /// would lose its protection.
    pub fn refuse_encrypted(mut self, refuse: bool) -> Self {
        self.refuse_encrypted = refuse;
        self
    }

    /// Whether encrypted documents are refused.
    pub fn refuses_encrypted(&self) -> bool {
        self.refuse_encrypted
    }

    /// Refuse a document whose page count falls outside `accepted`.
    pub fn page_count(mut self, accepted: RangeInclusive<usize>) -> Self {
        self.page_count = Some(accepted);
        self
    }

    /// Refuse data larger than `bytes`.
    pub fn max_file_bytes(mut self, bytes: usize) -> Self {
        self.max_file_bytes = bytes;
        self
    }

    /// What operations on the document may spend, and until when ([`Limits`]).
    pub fn limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }
}

/// An opened PDF document: the input, read lazily and never changed, plus the objects modified
/// or added since, which a save writes out.
///
/// Reading pages ([`Document::page_count`], [`Document::geometry`], [`Document::census`]) sees
/// the input only. Objects read with [`Document::object`] see the modifications.
pub struct Document {
    /// Shared, so that a reader can keep it alive with what it parsed from it.
    pub(crate) pdf: Arc<Pdf>,
    trailer: BaseTrailer,
    overlay: BTreeMap<ObjId, Object>,
    /// Each page object, and its index in hayro's page tree.
    page_index: HashMap<ObjId, usize>,
    direct: Direct,
    strays: Strays,
    /// The catalog as the pages were found from it, read when the document opened.
    catalog: Option<Object>,
    /// Pages added after those of the input ([`Document::append_pages`]), with their geometry.
    pub(crate) appended: Vec<(ObjId, PageGeometry)>,
    /// The rotation of input pages turned since ([`Document::rotate_pages`]), by index.
    rotations: HashMap<usize, Rotation>,
    /// The crop box of input pages given one since ([`Document::set_crop_box`]), by index.
    crop_boxes: HashMap<usize, Rect>,
    /// The user unit of input pages given one since ([`Document::set_user_unit`]), by index.
    user_units: HashMap<usize, f64>,
    info: Option<ObjId>,
    next_number: u32,
    /// The highest object number the file defines, read from its bytes when first needed.
    highest_defined: OnceLock<u32>,
    geometry: OnceLock<Vec<PageGeometry>>,
    pub(crate) limits: Limits,
    /// The pages [`Document::check_page`] found within the limits: neither the input nor the
    /// limits change, so a page is walked once.
    checked: Mutex<HashSet<usize>>,
    /// The bytes each stream counted by [`Document::check_page`] decodes to: the font programs
    /// pages share are decoded once.
    streams: Mutex<HashMap<ObjectIdentifier, u64>>,
    /// The document as it stands, saved and read again, while nothing changes it
    /// ([`Document::reopened_if_modified`]).
    view: Mutex<Option<Arc<Document>>>,
    /// Content was taken out ([`Document::mark_redacted`]).
    redacted: bool,
}

impl fmt::Debug for Document {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Document")
            .field("page_count", &self.page_count())
            .finish_non_exhaustive()
    }
}

impl Document {
    /// Open a document from its bytes.
    ///
    /// # Errors
    /// [`Error::PasswordRequired`] when the password does not open it, [`Error::Malformed`] when
    /// it cannot be read even after repair, [`Error::PagesMissing`] when it declares more pages
    /// than can be read, [`Error::PageCountOutOfRange`] or [`Error::LimitExceeded`] when it falls
    /// outside the options' bounds.
    pub fn open(data: impl Into<Vec<u8>>, options: &OpenOptions) -> Result<Self> {
        let data: Vec<u8> = data.into();
        options.limits.check_time()?;
        if data.len() > options.max_file_bytes {
            return Err(Error::LimitExceeded {
                what: "max_file_bytes",
            });
        }
        // hayro bounds nothing of what it reads as it opens the document.
        let checked = check_opening(data, &options.password, &options.limits)?;
        let pdf =
            Pdf::new_with_password(checked.data, &options.password).map_err(
                |error| match error {
                    LoadPdfError::Decryption(_) => Error::PasswordRequired,
                    LoadPdfError::Invalid => Error::Malformed,
                },
            )?;
        let trailer = BaseTrailer::read(&pdf, checked.is_sound, &options.limits)?;
        if options.refuse_encrypted && trailer.encrypted() {
            return Err(Error::Encrypted);
        }
        let mut document = Self {
            info: trailer.info(),
            next_number: trailer.size().unwrap_or(1).max(1),
            trailer,
            overlay: BTreeMap::new(),
            page_index: HashMap::new(),
            direct: Direct::new(),
            strays: Strays::of(&pdf),
            catalog: None,
            appended: Vec::new(),
            rotations: HashMap::new(),
            crop_boxes: HashMap::new(),
            user_units: HashMap::new(),
            highest_defined: OnceLock::new(),
            geometry: OnceLock::new(),
            checked: Mutex::new(HashSet::new()),
            streams: Mutex::new(HashMap::new()),
            view: Mutex::new(None),
            redacted: false,
            limits: options.limits,
            pdf: Arc::new(pdf),
        };
        document.number_direct_pages()?;
        let mut page_index = HashMap::new();
        for (index, id) in document.page_ids().into_iter().enumerate() {
            if let Some(id) = id {
                page_index.insert(id, index);
            }
        }
        document.page_index = page_index;
        // Measured now, before any other read: once hayro has repaired a damaged
        // cross-reference, an ancestor of a page can resolve to another object (hayro issue
        // #1746), and the geometry must stay what the page tree said when the document opened.
        let _ = document.geometry();
        // The catalog too: read later, a damaged file can resolve it to another definition
        // (hayro issue #1746), whose `/Pages` leads to other pages than those counted.
        document.catalog = document
            .load(document.catalog_id(), StreamData::Skip)
            .ok()
            .flatten();
        let count = document.page_count();
        // hayro skips a page it cannot read. A document that has lost pages is refused
        // rather than signed short. A /Count lower than the pages found is only a wrong count.
        if let Some(declared) = document.declared_page_count()
            && declared > i64::try_from(count).unwrap_or(i64::MAX)
        {
            return Err(Error::PagesMissing {
                found: count,
                declared,
            });
        }
        if let Some(accepted) = &options.page_count
            && !accepted.contains(&count)
        {
            return Err(Error::PageCountOutOfRange {
                count,
                accepted: accepted.clone(),
            });
        }
        document.limits.check_time()?;
        Ok(document)
    }

    /// Open the document stored at `path`.
    ///
    /// # Errors
    /// [`Error::Io`] when the file cannot be read, then as [`Document::open`].
    pub fn open_path(path: impl AsRef<Path>, options: &OpenOptions) -> Result<Self> {
        Self::open(std::fs::read(path)?, options)
    }

    /// Number of pages: those of the input, then those appended.
    pub fn page_count(&self) -> usize {
        self.pdf.pages().len() + self.appended.len()
    }

    /// The page count the root of the page tree declares (`/Count`), when it is a number.
    ///
    /// It can disagree with [`Document::page_count`], the pages actually found: in a damaged
    /// file, either the count lies or a page could not be read.
    pub fn declared_page_count(&self) -> Option<i64> {
        let xref = self.pdf.xref();
        xref.get::<Dict<'_>>(xref.root_id())?
            .get::<Dict<'_>>(b"Pages")?
            .get::<i64>(b"Count")
    }

    /// What operations on the document may spend, and until when.
    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// [`Error::Timeout`] once the deadline of [`Document::limits`] has passed: what a long
    /// operation calls between two steps.
    ///
    /// # Errors
    /// [`Error::Timeout`].
    /// Whether the document is encrypted (its trailer names an `/Encrypt` dictionary): its
    /// strings are read decrypted, but for the signature values, which are not encrypted.
    #[must_use]
    pub fn is_encrypted(&self) -> bool {
        self.trailer.encrypted()
    }

    /// Count the updates linked by the trailer to the revision ending at this byte offset.
    /// Returns `None` if the signed revision cannot be traced from the current trailer.
    pub fn revisions_after(&self, end: usize) -> Result<Option<usize>> {
        self.trailer.revisions_after(self.data(), end, &self.limits)
    }

    /// The document catalog (`/Root`).
    pub fn catalog_id(&self) -> ObjId {
        document_root(&self.pdf)
    }

    /// The page object of each page, in page order: those of the input as read from it, then
    /// those appended.
    pub fn page_ids(&self) -> Vec<Option<ObjId>> {
        self.pdf
            .pages()
            .iter()
            .enumerate()
            .map(|(index, page)| match self.direct.get(&index) {
                Some((own, _)) => Some(*own),
                None => ObjId::from_hayro(page.raw().obj_id()?.into()),
            })
            .chain(self.appended.iter().map(|(id, _)| Some(*id)))
            .collect()
    }

    /// The document information dictionary (`/Info`), if any.
    pub fn info_id(&self) -> Option<ObjId> {
        self.info
    }

    /// Set or remove the document information dictionary.
    pub fn set_info_id(&mut self, info: Option<ObjId>) {
        self.info = info;
    }

    /// Whether an object was replaced or added since the document was opened. Consumers of
    /// the underlying parser can read the current pages with [`Document::reopened_if_modified`].
    pub fn is_modified(&self) -> bool {
        !self.overlay.is_empty()
    }

    /// A new document of pages `pages` of this one (from 0, the end excluded; at least one),
    /// each with everything it reaches (contents, resources, annotations and their links), as
    /// [`Document::append_pages`] copies them: the outlines, the form and the structure tree are
    /// left behind, and a link to a page left out leads nowhere.
    ///
    /// # Errors
    /// [`Error::InvalidArgument`] for an empty range or pages this document does not have; as
    /// [`Document::append_pages`].
    pub fn extract_pages(&self, pages: std::ops::Range<usize>) -> Result<Document> {
        if pages.is_empty() || pages.end > self.page_count() {
            return Err(Error::InvalidArgument { what: "page range" });
        }
        let mut out = Document::empty()?;
        out.limits = self.limits;
        out.append_page_range(self, pages)?;
        Ok(out)
    }

    /// The document as it stands, for what reads pages: `None` when nothing was modified (read
    /// this one), else its full save opened again, with the same limits. The copy is kept until
    /// the document changes again: reading many pages of a modified document costs one save.
    ///
    /// # Errors
    /// As [`Document::save`] and [`Document::open`].
    pub fn reopened_if_modified(&self) -> Result<Option<Arc<Document>>> {
        if !self.is_modified() {
            return Ok(None);
        }
        let mut view = self
            .view
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(view) = view.as_ref() {
            return Ok(Some(Arc::clone(view)));
        }
        let saved = self.save(&SaveOptions::default())?;
        // Already in memory: the bound on the input's size is not this one's.
        let options = OpenOptions::default()
            .limits(self.limits)
            .max_file_bytes(usize::MAX);
        let reopened = Arc::new(Document::open(saved, &options)?);
        *view = Some(Arc::clone(&reopened));
        Ok(Some(reopened))
    }

    /// The document as it stands, opened again with its objects under their numbers, for what
    /// reads its pages before changing them (`sealwax-text`'s redaction): its incremental save,
    /// or, when it cannot have one (encrypted, its cross-reference repaired), every object it
    /// reaches written anew, decrypted. Made even when it is redacted: the copy is marked so as
    /// well. Not a stable interface.
    ///
    /// # Errors
    /// As [`Document::save`] and [`Document::open`].
    #[doc(hidden)]
    pub fn reopened_keeping_numbers(&self) -> Result<Document> {
        let options = OpenOptions::default()
            .limits(self.limits)
            .max_file_bytes(usize::MAX);
        let data = match save::incremental(self) {
            Ok(data) => data,
            Err(Error::Unsupported { .. }) => save::keeping_numbers(self)?,
            Err(error) => return Err(error),
        };
        let mut reopened = Document::open(data, &options)?;
        reopened.redacted = self.redacted;
        Ok(reopened)
    }

    /// Mark content as taken out of the document (redacted): [`Document::save_incremental`]
    /// refuses it from then on, since the bytes it was opened from, which an incremental save
    /// keeps, still hold that content. Save it whole instead. `sealwax_text::redact` marks the
    /// documents it changes; so do `sealwax_annots::remove_signatures`, and
    /// `sealwax_annots::clear_template` when it clears a signature, and [`Document::remove_form`]
    /// when signature data goes with the form (flattening, [`Document::clear_flattened_form`]).
    pub fn mark_redacted(&mut self) {
        self.redacted = true;
    }

    /// Whether content was taken out of the document since it was opened
    /// ([`Document::mark_redacted`]).
    pub fn is_redacted(&self) -> bool {
        self.redacted
    }

    /// Save in full: everything reachable is rewritten and renumbered, decrypted, or encrypted as
    /// the options say.
    ///
    /// # Errors
    /// [`Error::Unsupported`] for a document without pages, [`Error::Malformed`] when the
    /// catalog cannot be read, [`Error::LimitExceeded`] when an object nests deeper than sealwax
    /// accepts, [`Error::EncryptionNotKept`] when the options ask for it and it cannot be,
    /// [`Error::SaveCheck`] when the output does not read back.
    pub fn save(&self, options: &SaveOptions) -> Result<Vec<u8>> {
        save::full(self, options)
    }

    /// Save as an incremental update: the input bytes unchanged, followed by the modified and
    /// added objects. The input is returned as is when nothing changed.
    ///
    /// # Errors
    /// [`Error::Unsupported`] when the input is encrypted or its cross-reference had to be
    /// repaired: save it in full first, which sealwax always does before signing. The same when
    /// content was redacted ([`Document::mark_redacted`]): the input would keep it.
    /// [`Error::SaveCheck`] when the output does not read back.
    pub fn save_incremental(&self) -> Result<Vec<u8>> {
        if self.redacted {
            return Err(Error::Unsupported {
                what: "an incremental save of a document content was taken out of (redacted, \
                       or signatures removed), which would keep it: save it whole",
            });
        }
        save::incremental(self)
    }

    /// The hayro-syntax document underneath, for the other crates of the workspace that read
    /// content with hayro (`sealwax-text`). Not a stable interface.
    #[doc(hidden)]
    pub fn hayro(&self) -> &Pdf {
        &self.pdf
    }

    /// The hayro-syntax document underneath, shared: for a reader that keeps what it parsed
    /// from it (fonts) from one call to the next. Not a stable interface.
    #[doc(hidden)]
    pub fn hayro_shared(&self) -> Arc<Pdf> {
        Arc::clone(&self.pdf)
    }

    pub(crate) fn data(&self) -> &[u8] {
        self.pdf.data().as_ref()
    }

    pub(crate) fn pdf(&self) -> &Pdf {
        &self.pdf
    }

    pub(crate) fn base_trailer(&self) -> &BaseTrailer {
        &self.trailer
    }

    pub(crate) fn overlay(&self) -> &BTreeMap<ObjId, Object> {
        &self.overlay
    }
}

fn document_root(pdf: &Pdf) -> ObjId {
    let root = pdf.xref().root_id();
    ObjId {
        number: root.obj_number,
        generation: u16::try_from(root.gen_number).unwrap_or(0),
    }
}
