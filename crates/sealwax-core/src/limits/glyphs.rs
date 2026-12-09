//! The glyphs of Type 3 fonts the pages show, kept as the pages are recorded: each is a content, and
//! those only the text taken out showed may be drawings of it.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use hayro_syntax::content::Instruction;
use hayro_syntax::object::{Array, Dict, Object, Stream};
use hayro_syntax::page::Resources;

use super::Walker;
use super::operands::shown_strings;
use super::text::{Text, is_type3};
use super::walker::{resource_key, start_of};
use crate::error::Result;

/// The names an encoding gives to codes.
type Names = HashMap<u8, Vec<u8>>;

/// What was recorded of the glyphs shown.
#[derive(Default)]
pub(super) struct ShownGlyphs<'a> {
    /// The encoding of each font, by where it is.
    encodings: HashMap<usize, Rc<Names>>,
    /// The codes shown of each, with the resources its glyphs inherit; none for all of them.
    shown: HashSet<(usize, [usize; 7], Option<u8>)>,
    _fonts: std::marker::PhantomData<Dict<'a>>,
}

impl<'a> Walker<'a> {
    /// Record the glyphs `instruction` shows while `text` is set.
    pub(super) fn record_shown(
        &mut self,
        instruction: &Instruction<'_, '_>,
        resources: &Resources<'a>,
        text: &Text<'a>,
    ) -> Result<()> {
        let Some(drawn) = &mut self.drawn else {
            return Ok(());
        };
        let Some(font) = &text.font else {
            // A font hayro does not find may be set where another reader draws this.
            if text.inherited {
                drawn.insert_any_glyph();
            }
            return Ok(());
        };
        let font = font.clone();
        let mut codes = [false; 256];
        shown_strings(instruction, |shown| {
            for code in shown {
                codes[usize::from(*code)] = true;
            }
        });
        for (code, _) in (0..=u8::MAX).zip(codes).filter(|(_, shown)| *shown) {
            self.record_glyph(&font, resources, code)?;
        }
        Ok(())
    }

    /// Record the glyph of `font` that `code` shows: all of them when its name is not known.
    fn record_glyph(&mut self, font: &Dict<'a>, resources: &Resources<'a>, code: u8) -> Result<()> {
        let place = start_of(font.data());
        let key = resource_key(resources);
        let shown = &mut self.unread.glyphs.shown;
        if shown.contains(&(place, key, None)) || !shown.insert((place, key, Some(code))) {
            return Ok(());
        }
        let encodings = &mut self.unread.glyphs.encodings;
        let names = Rc::clone(
            encodings
                .entry(place)
                .or_insert_with(|| Rc::new(differences(font))),
        );
        let Some(name) = names.get(&code) else {
            return self.record_font(font, resources);
        };
        if let Some(procedures) = font.get::<Dict<'a>>(b"CharProcs") {
            if let Some(drawn) = &mut self.drawn {
                drawn.insert_glyph(&procedures, name);
            }
            self.record_procedure(font, &procedures, name, resources)?;
        }
        Ok(())
    }

    /// Record all the glyphs of `font`, if it is a Type 3 one.
    pub(super) fn record_font(&mut self, font: &Dict<'a>, resources: &Resources<'a>) -> Result<()> {
        let key = (start_of(font.data()), resource_key(resources), None);
        if self.drawn.is_none() || !is_type3(font) || !self.unread.glyphs.shown.insert(key) {
            return Ok(());
        }
        let Some(procedures) = font.get::<Dict<'a>>(b"CharProcs") else {
            return Ok(());
        };
        if let Some(drawn) = &mut self.drawn {
            drawn.insert_all_glyphs(&procedures);
        }
        for name in procedures.keys() {
            self.record_procedure(font, &procedures, &name, resources)?;
        }
        Ok(())
    }

    fn record_procedure(
        &mut self,
        font: &Dict<'a>,
        procedures: &Dict<'a>,
        name: &[u8],
        resources: &Resources<'a>,
    ) -> Result<()> {
        self.tick()?;
        if let Some(procedure) = procedures.get::<Stream<'a>>(name) {
            let own = font.get::<Dict<'a>>(b"Resources").map(Resources::new);
            let own = own.as_ref().unwrap_or(resources);
            // What the font does not have is looked for in the resources of what shows it.
            let place = start_of(procedure.dict().data());
            let key = (place, Some(resource_key(resources)), Some(usize::MAX));
            self.start_needs();
            self.form(&procedure, own, &Text::default())?;
            self.end_needs(key);
            self.record_needs(&key, resources)?;
        }
        Ok(())
    }
}

/// The names the encoding of `font` gives to codes itself.
fn differences(font: &Dict<'_>) -> Names {
    let mut names = Names::new();
    let encoding = font.get::<Dict<'_>>(b"Encoding");
    let Some(differences) = encoding.and_then(|it| it.get::<Array<'_>>(b"Differences")) else {
        return names;
    };
    let mut code: Option<u8> = None;
    for item in differences.iter::<Object<'_>>() {
        match item {
            Object::Number(first) => code = u8::try_from(first.as_i64()).ok(),
            Object::Name(name) => {
                if let Some(at) = code {
                    names.insert(at, name.to_vec());
                    code = at.checked_add(1);
                }
            }
            _ => {}
        }
    }
    names
}
