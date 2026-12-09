//! The font text is shown with, followed as the interpreter sets, saves and restores it: the glyphs
//! of a Type 3 font are contents of their own, drawn with the resources of what shows them when the
//! font has none.

use hayro_syntax::content::Instruction;
use hayro_syntax::object::{Dict, Name};
use hayro_syntax::page::Resources;

use super::named::Known;
use super::operands::shown_bytes;
use super::walker::start_of;
use super::{Walker, exceeded};
use crate::error::Result;

/// How many states hayro keeps saved one in another, forms included: past them, a font is not
/// restored.
const MAX_SAVED: usize = 1 << 16;
/// Past how many a page that uses a Type 3 font is refused: fewer, for those hayro saves itself
/// around each content.
const MAX_FOLLOWED: usize = 60_000;
/// The states hayro saves around a form, at most.
const SAVED_AROUND: usize = 4;

/// The font text is shown with.
#[derive(Clone, Default)]
pub(super) struct Text<'a> {
    /// It, when it is a Type 3 one.
    pub(super) font: Option<Dict<'a>>,
    /// What a glyph costs past its own with the resources of the content, once known.
    glyph: Option<u64>,
    /// Whether the content started with it.
    pub(super) inherited: bool,
}

impl Text<'_> {
    /// Where the Type 3 font is.
    pub(super) fn place(&self) -> Option<usize> {
        self.font.as_ref().map(|font| start_of(font.data()))
    }
}

/// The states of a content, and what it named.
pub(super) struct States<'a> {
    pub(super) current: Text<'a>,
    saved: Vec<Text<'a>>,
    /// Those saved past [`MAX_SAVED`].
    overflow: usize,
    pub(super) known: Known<'a>,
}

impl<'a> States<'a> {
    /// Those of a content drawn while `text` is.
    pub(super) fn new(text: &Text<'a>) -> Self {
        Self {
            current: Text {
                font: text.font.clone(),
                glyph: None,
                inherited: true,
            },
            saved: Vec::new(),
            overflow: 0,
            known: Known::new(),
        }
    }
}

/// What walking a content or a font found.
#[derive(Clone, Copy, Default)]
pub(super) struct Walked {
    pub(super) cost: u64,
    /// The most states it saves one in another, with what it draws.
    deepest: usize,
    /// Whether it sets a Type 3 font, or draws what does.
    type3: bool,
    /// Whether it shows text in the font it starts with.
    pub(super) inherits_font: bool,
}

/// What is known of the content being walked.
#[derive(Default)]
pub(super) struct Frame {
    saved: usize,
    found: Walked,
}

impl<'a> Walker<'a> {
    /// What `walk` finds in a content or a font of its own.
    pub(super) fn apart(&mut self, walk: impl FnOnce(&mut Self) -> Result<u64>) -> Result<Walked> {
        let around = std::mem::take(&mut self.frame);
        let cost = walk(self)?;
        let walked = std::mem::replace(&mut self.frame, around).found;
        Ok(Walked { cost, ..walked })
    }

    /// What `walk`, all a page draws, costs.
    pub(super) fn whole(&mut self, walk: impl FnOnce(&mut Self) -> Result<u64>) -> Result<u64> {
        let walked = self.apart(walk)?;
        if walked.type3 && walked.deepest > MAX_FOLLOWED && self.drawn.is_none() {
            return Err(exceeded("saved states"));
        }
        Ok(walked.cost)
    }

    /// The content being walked draws what was `walked`, while `text` is set.
    pub(super) fn draws(&mut self, walked: &Walked, text: &Text<'_>) {
        let deepest = self.frame.saved + walked.deepest + SAVED_AROUND;
        let found = &mut self.frame.found;
        found.deepest = found.deepest.max(deepest);
        found.type3 |= walked.type3;
        found.inherits_font |= walked.inherits_font && text.inherited;
    }

    pub(super) fn save(&mut self, states: &mut States<'a>) {
        self.frame.saved += 1;
        let found = &mut self.frame.found;
        found.deepest = found.deepest.max(self.frame.saved);
        if states.saved.len() < MAX_SAVED {
            states.saved.push(states.current.clone());
        } else {
            states.overflow += 1;
        }
    }

    pub(super) fn restore(&mut self, states: &mut States<'a>) {
        self.frame.saved = self.frame.saved.saturating_sub(1);
        if states.overflow > 0 {
            states.overflow -= 1;
        } else if let Some(saved) = states.saved.pop() {
            states.current = saved;
        }
    }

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
        let font = font.filter(is_type3);
        self.frame.found.type3 |= font.is_some();
        states.current = Text {
            font,
            glyph: Some(glyph),
            inherited: false,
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
        self.record_shown(instruction, resources, &states.current)?;
        let text = &mut states.current;
        self.frame.found.inherits_font |= text.inherited;
        let glyph = match (text.glyph, &text.font) {
            (Some(glyph), _) => glyph,
            (None, Some(font)) => self.font(font, resources)?,
            (None, None) => 0,
        };
        text.glyph = Some(glyph);
        Ok(shown.saturating_mul(glyph.saturating_add(1)))
    }
}

pub(super) fn is_type3(font: &Dict<'_>) -> bool {
    font.get::<Name<'_>>(b"Subtype").as_deref() == Some(b"Type3")
}
