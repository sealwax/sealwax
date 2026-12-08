//! The font text is shown with, followed as the interpreter sets, saves and restores it: the glyphs
//! of a Type 3 font are contents of their own, drawn with the resources of what shows them when the
//! font has none.

use hayro_syntax::content::Instruction;
use hayro_syntax::object::{Dict, Name};
use hayro_syntax::page::Resources;

use super::named::Known;
use super::operands::shown_bytes;
use super::{Walker, exceeded};
use crate::error::Result;

/// How many states may be saved one in another: hayro keeps 65,536, those it saves around each
/// content included, and restores no font past them.
const MAX_SAVED: usize = 60_000;

#[derive(Clone, Default)]
struct Text<'a> {
    /// The font, when it is a Type 3 one.
    font: Option<Dict<'a>>,
    /// What a glyph costs past its own with the resources of the content, once known.
    glyph: Option<u64>,
}

/// The states of a content, and what it named.
pub(super) struct States<'a> {
    current: Text<'a>,
    saved: Vec<Text<'a>>,
    pub(super) known: Known<'a>,
}

impl<'a> States<'a> {
    /// Those of a content drawn while `font` is set.
    pub(super) fn new(font: Option<&Dict<'a>>) -> Self {
        Self {
            current: Text {
                font: font.cloned(),
                glyph: None,
            },
            saved: Vec::new(),
            known: Known::new(),
        }
    }

    /// The Type 3 font a form drawn now starts with.
    pub(super) fn font(&self) -> Option<Dict<'a>> {
        self.current.font.clone()
    }

    /// Whether the state could be saved.
    pub(super) fn save(&mut self) -> bool {
        let has_room = self.saved.len() < MAX_SAVED;
        if has_room {
            self.saved.push(self.current.clone());
        }
        has_room
    }

    pub(super) fn restore(&mut self) {
        if let Some(saved) = self.saved.pop() {
            self.current = saved;
        }
    }
}

impl<'a> Walker<'a> {
    /// Set `font`, or one hayro does not find.
    pub(super) fn set_font(
        &mut self,
        font: Option<Dict<'a>>,
        resources: &Resources<'a>,
        states: &mut States<'a>,
    ) -> Result<()> {
        let glyph = match &font {
            Some(font) => self.font(font, resources)?,
            None => 0,
        };
        states.current = Text {
            font: font.filter(is_type3),
            glyph: Some(glyph),
        };
        Ok(())
    }

    /// What the text `instruction` shows costs.
    pub(super) fn shown(
        &mut self,
        instruction: &Instruction<'_, '_>,
        resources: &Resources<'a>,
        states: &mut States<'a>,
    ) -> Result<u64> {
        let shown = shown_bytes(instruction);
        self.peaks.shown_bytes = self.peaks.shown_bytes.max(shown);
        if shown > self.limits.max_shown_bytes {
            return Err(exceeded("max_shown_bytes"));
        }
        let glyph = match (states.current.glyph, states.font()) {
            (Some(glyph), _) => glyph,
            (None, Some(font)) => self.font(&font, resources)?,
            (None, None) => 0,
        };
        states.current.glyph = Some(glyph);
        Ok(shown.saturating_mul(glyph.saturating_add(1)))
    }
}

pub(super) fn is_type3(font: &Dict<'_>) -> bool {
    font.get::<Name<'_>>(b"Subtype").as_deref() == Some(b"Type3")
}
