//! What the pages draw, kept as [`Walker`] walks them: a copy of the pages alone leaves the rest
//! behind. What hayro does not read and another reader may draw counts as drawn.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use hayro_syntax::content::Instruction;
use hayro_syntax::object::{Dict, Name, Object, ObjectIdentifier, Stream};
use hayro_syntax::page::{Page, Resources};

use super::fonts::state_font;
use super::glyphs::ShownGlyphs;
use super::named::{Kind, written};
use super::text::Text;
use super::walker::{CostKey, resource_key, start_of};
use super::work::as_u64;
use super::{Limits, Walker, exceeded};
use crate::error::{Error, Result};
use crate::object::ObjId;

/// What the pages draw, and what their contents name.
#[derive(Debug, Clone, Default)]
pub(crate) struct Drawn {
    /// The forms, images and tiling patterns drawing the pages reads, masks included.
    streams: HashSet<ObjId>,
    /// The names used, with the entry of the resources that holds each (`/CharProcs` for the
    /// glyphs of a Type 3 font) and the object it is written in.
    names: HashSet<Named>,
    /// The entries used whole.
    whole: HashSet<(ObjId, &'static [u8])>,
    /// Whether a name was used in what has no number, or a glyph of a font not known.
    unsure: Unsure,
    /// What the resources of contents that cannot be decoded name: the resources, as in `names`,
    /// and the object each name leads to.
    doubtful: HashMap<Named, Option<ObjId>>,
}

/// A name of resources: the object these are written in, their entry that has it, and the name.
type Named = (ObjId, &'static [u8], Vec<u8>);

#[derive(Debug, Clone, Copy, Default)]
struct Unsure {
    names: bool,
    glyphs: bool,
}

impl Drawn {
    pub(crate) fn has(&self, stream: ObjId) -> bool {
        self.streams.contains(&stream)
    }

    /// Whether a content uses `name`, in `entry` of resources written in `holder`.
    pub(crate) fn uses(&self, holder: ObjId, entry: &'static [u8], name: &[u8]) -> bool {
        self.unsure.names
            || (self.unsure.glyphs && entry == GLYPHS)
            || self.whole.contains(&(holder, entry))
            || self.names.contains(&(holder, entry, name.to_vec()))
    }

    fn insert(&mut self, holder: Option<ObjectIdentifier>, entry: &'static [u8], name: &[u8]) {
        match holder.and_then(number) {
            Some(holder) => {
                self.names.insert((holder, entry, name.to_vec()));
            }
            None => self.unsure.names = true,
        }
    }

    /// Take what contents that cannot be decoded name as used, when others draw it too.
    ///
    /// # Errors
    /// [`Error::Unsupported`] when none does: whether it is drawn is not known.
    fn settle(mut self) -> Result<Self> {
        for ((holder, entry, name), object) in std::mem::take(&mut self.doubtful) {
            let is_drawn = object.is_some_and(|id| self.has(id));
            if !is_drawn && !self.uses(holder, entry, &name) {
                return Err(Error::Unsupported {
                    what: "a redacted copy of a document with a content that cannot be decoded: \
                           what it draws is not known",
                });
            }
            self.names.insert((holder, entry, name));
        }
        Ok(self)
    }

    pub(super) fn insert_glyph(&mut self, procedures: &Dict<'_>, name: &[u8]) {
        self.insert(procedures.obj_id(), GLYPHS, name);
    }

    pub(super) fn insert_all_glyphs(&mut self, procedures: &Dict<'_>) {
        match procedures.obj_id().and_then(number) {
            Some(holder) => {
                self.whole.insert((holder, GLYPHS));
            }
            None => self.unsure.names = true,
        }
    }

    /// Text is shown in a font not known: it may be any.
    pub(super) fn insert_any_glyph(&mut self) {
        self.unsure.glyphs = true;
    }
}

/// The entry of a Type 3 font that holds its glyphs.
pub(crate) const GLYPHS: &[u8] = b"CharProcs";

fn number(id: ObjectIdentifier) -> Option<ObjId> {
    Some(ObjId {
        number: id.obj_number,
        generation: u16::try_from(id.gen_number).ok()?,
    })
}

impl<'a> Walker<'a> {
    /// As [`Walker::new`], keeping what the pages of a file of `bytes` draw
    /// ([`Walker::into_drawn`]).
    pub(crate) fn recording(limits: Limits, bytes: usize) -> Self {
        let mut walker = Self::new(limits);
        walker.drawn = Some(Drawn::default());
        walker.readable = MAX_READ.saturating_add(as_u64(bytes).saturating_mul(READ_PER_BYTE));
        walker
    }

    /// Count `bytes` read of a content, or of what it names.
    pub(super) fn take_readable(&mut self, bytes: usize) -> Result<()> {
        let left = self.readable.checked_sub(as_u64(bytes));
        self.readable = left.ok_or(exceeded("contents"))?;
        Ok(())
    }

    /// What the pages walked draw.
    ///
    /// # Errors
    /// [`Error::Unsupported`] when it is not known: a content cannot be decoded, and its resources
    /// name what no other draws.
    pub(crate) fn into_drawn(self) -> Result<Drawn> {
        self.drawn.unwrap_or_default().settle()
    }

    pub(super) fn record(&mut self, stream: &Stream<'_>) {
        if let (Some(drawn), Some(id)) = (&mut self.drawn, stream.dict().obj_id()) {
            drawn.streams.extend(number(id));
        }
    }

    /// Record that a content uses `name`, if `resources` have it: hayro does not find there what
    /// leads back to it, and another reader may draw it.
    pub(super) fn record_used(&mut self, kind: Kind, name: &Name<'_>, resources: &Resources<'a>) {
        if let Some(drawn) = &mut self.drawn
            && kind.of(resources).contains_key(name)
        {
            drawn.insert(kind.of(resources).obj_id(), kind.entry(), name);
        }
    }

    /// Record all the names `instruction` has: another reader may take another than hayro does.
    pub(super) fn record_operands(
        &mut self,
        kind: Kind,
        instruction: &Instruction<'_, '_>,
        resources: &Resources<'a>,
    ) {
        if self.drawn.is_none() || instruction.operands().count() < 2 {
            return;
        }
        for operand in instruction.operands() {
            if let Object::Name(name) = operand {
                self.record_used(kind, name, resources);
            }
        }
    }

    /// Record what `unread` names in `resources`: the end of a content, past where hayro reads.
    pub(super) fn record_unread(&mut self, unread: &[u8], resources: &Resources<'a>) -> Result<()> {
        if self.drawn.is_none() {
            return Ok(());
        }
        for name in names(unread) {
            for kind in DRAWN {
                if !self.record_name(kind, &name, resources)? {
                    self.need(kind, &name);
                }
            }
        }
        Ok(())
    }

    /// Record all that `resources` names as doubtful: those of a content that cannot be decoded.
    pub(super) fn record_doubt(&mut self, resources: &Resources<'a>) -> Result<()> {
        if self.drawn.is_none() || !self.unread.whole.insert(resource_key(resources)) {
            return Ok(());
        }
        for kind in DRAWN {
            let named = kind.of(resources);
            for name in named.keys() {
                self.tick()?;
                let Some(drawn) = &mut self.drawn else {
                    return Ok(());
                };
                let object = named.get_ref(&*name).and_then(|id| number(id.into()));
                match named.obj_id().and_then(number) {
                    Some(holder) => {
                        let name = (holder, kind.entry(), name.to_vec());
                        drawn.doubtful.insert(name, object);
                    }
                    None => drawn.unsure.names = true,
                }
            }
        }
        Ok(())
    }

    /// Keep that the form or the font being walked names what its resources do not have: other
    /// readers then look for it in those of what draws it.
    pub(super) fn need(&mut self, kind: Kind, name: &Name<'_>) {
        if self.drawn.is_some()
            && DRAWN.contains(&kind)
            && let Some((_, needs)) = self.unread.walked.last_mut()
            && needs.len() < MAX_NEEDS
        {
            needs.insert((kind, name.to_vec()));
        }
    }

    /// Start to keep what a form or a font needs.
    pub(super) fn start_needs(&mut self) {
        if self.drawn.is_some() {
            self.unread.walks += 1;
            let walk = self.unread.walks;
            self.unread.walked.push((walk, Needs::new()));
        }
    }

    /// Keep what `key`, now walked, needs.
    pub(super) fn end_needs(&mut self, key: CostKey) {
        if let Some((_, needs)) = self.unread.walked.pop()
            && !needs.is_empty()
        {
            self.unread.needs.insert(key, Rc::new(needs));
        }
    }

    /// Record what `key` needs in `resources`, those of what draws it, which may itself be drawn
    /// with others.
    pub(super) fn record_needs(&mut self, key: &CostKey, resources: &Resources<'a>) -> Result<()> {
        let Some(needs) = self.unread.needs.get(key).cloned() else {
            return Ok(());
        };
        // Once for all the times a content draws it.
        let walk = self.unread.walked.last().map_or(0, |(walk, _)| *walk);
        let drawn = (walk, *key, resource_key(resources));
        if !self.unread.passed_on.insert(drawn) {
            return Ok(());
        }
        for (kind, name) in needs.iter() {
            let name = Name::new_unescaped(name);
            self.record_name(*kind, &name, resources)?;
            self.need(*kind, &name);
        }
        Ok(())
    }

    /// Record what the resources of `page` name as doubtful when a part of its content cannot be
    /// decoded.
    pub(super) fn record_unreadable(&mut self, page: &Page<'a>) -> Result<()> {
        if self.drawn.is_none() {
            return Ok(());
        }
        let unreadable = match page.raw().get::<Object<'a>>(b"Contents") {
            Some(Object::Stream(content)) => content.decoded_data().is_err(),
            Some(Object::Array(parts)) => parts
                .filter_iter::<Stream<'a>>()
                .any(|part| part.decoded_data().is_err()),
            _ => false,
        };
        if unreadable {
            self.record_doubt(page.resources())?;
        }
        Ok(())
    }

    /// Record what `annotation` shows under the pointer, or once its redaction is applied.
    pub(super) fn record_other_appearances(
        &mut self,
        annotation: &Dict<'a>,
        resources: &Resources<'a>,
    ) -> Result<()> {
        if self.drawn.is_none() {
            return Ok(());
        }
        if let Some(appearances) = annotation.get::<Dict<'a>>(b"AP") {
            self.appearances(&appearances, b"R", resources)?;
            self.appearances(&appearances, b"D", resources)?;
        }
        self.appearances(annotation, b"RO", resources)?;
        Ok(())
    }

    /// Keep what `name` is in `resources`, if it is there, to walk it once what names it is walked:
    /// what is unread may name all there is, which would nest as deep.
    pub(super) fn record_name(
        &mut self,
        kind: Kind,
        name: &Name<'_>,
        resources: &Resources<'a>,
    ) -> Result<bool> {
        self.tick()?;
        self.record_used(kind, name, resources);
        let Some(object) = kind.of(resources).get::<Object<'a>>(name) else {
            return Ok(false);
        };
        if let Some(written) = written(&object)
            && self
                .unread
                .known
                .insert((kind, start_of(written), resource_key(resources)))
        {
            self.unread.pending.push((kind, object, resources.clone()));
        }
        Ok(true)
    }

    /// Walk what [`Walker::record_name`] kept.
    pub(super) fn record_pending(&mut self) -> Result<()> {
        while let Some((kind, object, resources)) = self.unread.pending.pop() {
            match (kind, object) {
                (Kind::XObject, Object::Stream(xobject)) => {
                    self.xobject(&xobject, &resources, &Text::default())?;
                }
                (Kind::Pattern, pattern) => {
                    self.pattern(&pattern, &resources)?;
                }
                // The soft mask of a state and the glyphs of a font are forms.
                (Kind::State, Object::Dict(state)) => {
                    if let Some(font) = state_font(&state) {
                        self.font(&font, &resources)?;
                        self.record_font(&font, &resources)?;
                    }
                    self.graphics_state(&state, &resources)?;
                }
                (Kind::Font, Object::Dict(font)) => {
                    self.font(&font, &resources)?;
                    self.record_font(&font, &resources)?;
                }
                (Kind::Space, space) => self.record_spaces_in(&space, &resources)?,
                (Kind::Shading, shading) => self.record_spaces_of_shading(&shading, &resources)?,
                _ => {}
            }
        }
        Ok(())
    }
}

/// The bytes read to record what the pages draw, a content again for each page that draws it with
/// other resources, and what it names each time it does: some seconds, and more for a large file.
const MAX_READ: u64 = 1 << 30;
const READ_PER_BYTE: u64 = 64;

/// What contents name.
const DRAWN: [Kind; 7] = [
    Kind::XObject,
    Kind::Pattern,
    Kind::State,
    Kind::Font,
    Kind::Space,
    Kind::Shading,
    Kind::Properties,
];
/// The most names a form or a font is known to need.
const MAX_NEEDS: usize = 1024;

/// What a form or a font names that its resources do not have.
type Needs = HashSet<(Kind, Vec<u8>)>;

/// What hayro does not draw, and another reader may.
#[derive(Default)]
pub(super) struct Unread<'a> {
    pending: Vec<(Kind, Object<'a>, Resources<'a>)>,
    /// What was kept once, with the resources it inherits, by where each is.
    known: HashSet<(Kind, usize, [usize; 7])>,
    /// The resources of contents that cannot be decoded.
    whole: HashSet<[usize; 7]>,
    /// The forms and fonts walked so far.
    walks: u64,
    /// Those being walked, each in the one before, with what they need.
    walked: Vec<(u64, Needs)>,
    /// What those walked need, when it is something.
    needs: HashMap<CostKey, Rc<Needs>>,
    /// What was looked for already, in which walk and in which resources.
    passed_on: HashSet<(u64, CostKey, [usize; 7])>,
    pub(super) glyphs: ShownGlyphs<'a>,
}

/// The names written in `data`, whatever they are there for.
fn names(data: &[u8]) -> impl Iterator<Item = Name<'_>> {
    memchr::memchr_iter(b'/', data).filter_map(|slash| {
        let rest = &data[slash + 1..];
        let end = rest
            .iter()
            .position(|b| {
                matches!(b, b'\0' | b'\t' | b'\n' | b'\x0c' | b'\r' | b' ')
                    || b"()<>[]{}/%".contains(b)
            })
            .unwrap_or(rest.len());
        Name::new_escaped(&rest[..end])
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use hayro_syntax::Pdf;

    use super::*;

    fn walk(data: String, readable: u64) -> Result<()> {
        let pdf = Pdf::new(data.into_bytes()).unwrap();
        let mut walker = Walker::recording(Limits::default(), 0);
        walker.readable = readable;
        let mut pages = pdf.pages().iter();
        pages.try_for_each(|page| walker.page(page).map(|_| ()))
    }

    fn assert_needs(data: &str, bytes: std::ops::Range<u64>) {
        walk(data.to_owned(), bytes.end).unwrap();
        let refused = walk(data.to_owned(), bytes.start);
        let what = "contents";
        assert!(
            matches!(refused, Err(Error::LimitExceeded { what: found }) if found == what),
            "{refused:?}"
        );
    }

    /// A form without resources is read again for each page that draws it with others: a small file
    /// would keep a copy busy for minutes.
    #[test]
    fn what_is_read_for_all_the_pages_is_bounded() {
        let form = "n ".repeat(5_000);
        let mut data = format!(
            "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
             2 0 obj << /Type /Pages /Count 2 /Kids [5 0 R 6 0 R] >> endobj\n\
             3 0 obj << /Length 5 >> stream\n/F Do\nendstream endobj\n\
             4 0 obj << /Type /XObject /Subtype /Form /BBox [0 0 9 9] /Length {} >> stream\n\
             {form}\nendstream endobj\n",
            form.len()
        );
        for page in [5, 6] {
            data += &format!(
                "{page} 0 obj << /Type /Page /Parent 2 0 R /Contents 3 0 R \
                 /Resources << /XObject << /F 4 0 R >> >> >> endobj\n"
            );
        }
        data += "trailer << /Root 1 0 R >>\n";
        assert_needs(&data, 15_000..25_000);
    }

    /// A graphics state too long to be kept is read each time a content sets it.
    #[test]
    fn what_contents_name_is_bounded_too() {
        let content = "/G gs ".repeat(10);
        let data = format!(
            "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
             2 0 obj << /Type /Pages /Count 1 /Kids [5 0 R] >> endobj\n\
             3 0 obj << /Length {} >> stream\n{content}\nendstream endobj\n\
             4 0 obj << /Long ({}) >> endobj\n\
             5 0 obj << /Type /Page /Parent 2 0 R /Contents 3 0 R \
             /Resources << /ExtGState << /G 4 0 R >> >> >> endobj\n\
             trailer << /Root 1 0 R >>\n",
            content.len(),
            "a".repeat(100_000),
        );
        assert_needs(&data, 900_000..1_100_000);
    }
}
