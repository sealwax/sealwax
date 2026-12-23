//! Preserve the shaped glyph IDs, offsets and Unicode mapping from layout.

use std::collections::HashMap;
use std::sync::Arc;

use anyrender::recording::GlyphRunCommand;
use kurbo::Affine;
use sealwax_compose::{Font, Glyph, Item, TextMode, TextRun, font::FontProgram};
use sealwax_core::Result;
use umbruch::{font_usage::FontUsage, layout::text::font::GlyphIndex};

use crate::{Report, graphics, layout_error};

pub(super) struct Fonts {
    usage: FontUsage,
    // Umbruch creates a fresh blob per page around the same font data. The font map
    // owns those allocations for the whole conversion, including collection faces.
    faces: HashMap<(*const u8, u32), (usize, FontProgram)>,
}

impl Fonts {
    pub(super) fn new(usage: FontUsage) -> Self {
        Self {
            usage,
            faces: HashMap::new(),
        }
    }

    pub(super) fn draw(
        &mut self,
        run: GlyphRunCommand,
        fonts: &mut Vec<Font>,
        items: &mut Vec<Item>,
        alpha: f32,
        report: &mut Report,
    ) -> Result<()> {
        let Some(fill) = graphics::solid(&run.brush, alpha * run.brush_alpha) else {
            report.count("non-solid text");
            return Ok(());
        };
        let data = run.font_data.data.as_ref();
        let face = run.font_data.index;
        let entry = self.faces.entry((data.as_ptr(), face));
        let (index, font) = match entry {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                let program = Arc::new(data.to_vec());
                let parsed =
                    FontProgram::parse(Arc::clone(&program), face).ok_or_else(layout_error)?;
                fonts.push(Font::Program { program, face });
                e.insert((fonts.len() - 1, parsed))
            }
        };
        let mapping = self.usage.font(font.name());
        // PDF positions a run on one baseline. Combining marks can have their own.
        for group in run.glyphs.chunk_by(|a, b| a.y == b.y) {
            let first = group.first().ok_or_else(layout_error)?;
            let mut glyphs = Vec::with_capacity(group.len());
            for g in group {
                let id = GlyphIndex(g.id);
                let text = mapping
                    .and_then(|m| m.text(id).or_else(|| m.fallback_text(id)))
                    .unwrap_or_else(|| {
                        report.count("glyph without Unicode");
                        ""
                    });
                let id = u16::try_from(g.id).map_err(|_| layout_error())?;
                glyphs.push(Glyph {
                    id,
                    x: f64::from(g.x),
                    advance: font.advance(id),
                    text: text.into(),
                });
            }
            // Glyph outlines in a PDF point up, unlike the page's CSS coordinates.
            let matrix = run.transform
                * Affine::translate((0., f64::from(first.y)))
                * Affine::scale_non_uniform(1., -1.);
            items.push(Item::Text(TextRun {
                font: *index,
                size: f64::from(run.font_size),
                matrix: matrix.as_coeffs(),
                horizontal_scaling: 1.,
                mode: TextMode::Fill,
                fill,
                stroke: None,
                glyphs,
            }));
        }
        Ok(())
    }
}
